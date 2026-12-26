//! Match exhaustiveness checking.
//!
//! Operates on typed match expressions as a post-type-check pass.
//! Takes a subject type and match arms, returns diagnostics for
//! missing patterns. Does not modify the AST or environment.

use std::cell::Cell;
use std::collections::HashSet;

use crate::checker::Type;
use crate::checker::error_codes::ErrorCode;
use crate::diagnostic::Diagnostic;
use crate::lexer::span::Span;
use crate::parser::ast::{LiteralPattern, MatchArm, Pattern, PatternKind};

/// Represents a concrete value in a single slot of a tuple's product space.
#[derive(Clone)]
enum TupleSlotValue {
    Bool(bool),
    Variant(String, Vec<Self>),
    Tuple(Vec<Self>),
    Record(Vec<(String, Self)>),
    Unknown,
    StringLiteral(String),
}

struct CoverageBudget(Cell<usize>);

impl CoverageBudget {
    fn spend(&self, amount: usize) -> bool {
        let remaining = self.0.get();
        self.0.set(remaining.saturating_sub(amount));
        remaining >= amount
    }
}

fn irrefutable(pattern: &Pattern) -> bool {
    match &pattern.kind {
        PatternKind::Wildcard | PatternKind::Binding(_) => true,
        PatternKind::Tuple(patterns) => patterns.iter().all(irrefutable),
        PatternKind::Record { fields } => fields.iter().all(|(_, pattern)| irrefutable(pattern)),
        PatternKind::Array { elements, rest } => elements.is_empty() && rest.is_some(),
        _ => false,
    }
}

type FieldNames<'a> = dyn Fn(&str, &str) -> Option<Vec<String>> + 'a;

/// Missing constructors in declaration order, shared by diagnostics and quick fixes.
pub fn missing_variants<T>(
    subject: &Type,
    arms: &[MatchArm<T>],
    resolve_named: &dyn Fn(&Type) -> Type,
    field_names: &FieldNames<'_>,
) -> Vec<String> {
    let Type::Union { name, variants } = subject else {
        return Vec::new();
    };
    if arms
        .iter()
        .any(|arm| arm.guard.is_none() && irrefutable(&arm.pattern))
    {
        return Vec::new();
    }
    let covered = covered_variant_names(
        arms,
        variants,
        resolve_named,
        &CoverageBudget(Cell::new(16_384)),
        &|variant| field_names(name, variant),
    );
    variants
        .iter()
        .filter(|(variant, _)| !covered.contains(variant.as_str()))
        .map(|(variant, _)| variant.clone())
        .collect()
}

fn covers_constructor(
    pattern: &Pattern,
    value: &TupleSlotValue,
    names: Option<&[String]>,
    budget: &CoverageBudget,
) -> bool {
    if let PatternKind::Variant {
        name,
        fields: crate::parser::ast::VariantPatternFields::Named(patterns),
    } = &pattern.kind
    {
        let (Some(names), TupleSlotValue::Variant(variant, payload)) = (names, value) else {
            return false;
        };
        return variant == name
            && patterns.iter().all(|(label, pattern)| {
                names
                    .iter()
                    .position(|field| field == label)
                    .and_then(|index| payload.get(index))
                    .is_some_and(|field| pattern_covers_value(pattern, field, budget))
            });
    }
    pattern_covers_value(pattern, value, budget)
}

/// Collect variant names covered by unguarded arms.
fn covered_variant_names<'a, T>(
    arms: &[MatchArm<T>],
    variants: &'a [(String, Vec<Type>)],
    resolve_named: &dyn Fn(&Type) -> Type,
    budget: &CoverageBudget,
    field_names: &dyn Fn(&str) -> Option<Vec<String>>,
) -> HashSet<&'a str> {
    variants
        .iter()
        .filter(|(name, fields)| {
            // A constructor with unrestricted payloads covers its entire domain,
            // including recursive domains that cannot be enumerated.
            if arms.iter().any(|arm| {
                if arm.guard.is_some() {
                    return false;
                }
                let PatternKind::Variant {
                    name: arm_name,
                    fields: patterns,
                } = &arm.pattern.kind
                else {
                    return false;
                };
                if arm_name != name {
                    return false;
                }
                match patterns {
                    crate::parser::ast::VariantPatternFields::Positional(patterns) => {
                        patterns.len() == fields.len() && patterns.iter().all(irrefutable)
                    }
                    crate::parser::ast::VariantPatternFields::Named(patterns) => {
                        patterns.iter().all(|(_, pattern)| irrefutable(pattern))
                    }
                }
            }) {
                return true;
            }
            let names = field_names(name);
            // Unrestricted payload positions do not contribute to coverage.
            // In particular, do not expand a large tuple hidden behind `_`.
            let constrained = fields.iter().enumerate().map(|(index, ty)| {
                let unrestricted = arms.iter().filter(|arm| arm.guard.is_none()).filter_map(|arm| {
                    let PatternKind::Variant { name: arm_name, fields: patterns } = &arm.pattern.kind else {
                        return None;
                    };
                    if arm_name != name { return None; }
                    Some(match patterns {
                        crate::parser::ast::VariantPatternFields::Positional(patterns) => {
                            patterns.get(index).is_some_and(irrefutable)
                        }
                        crate::parser::ast::VariantPatternFields::Named(patterns) => {
                            names.as_ref().and_then(|names| names.get(index)).is_some_and(|field| {
                                patterns.iter().find(|(name, _)| name == field)
                                    .is_none_or(|(_, pattern)| irrefutable(pattern))
                            })
                        }
                    })
                }).all(|unrestricted| unrestricted);
                if unrestricted { Type::Unknown } else { ty.clone() }
            }).collect::<Vec<_>>();
            constructor_values(name, &constrained, resolve_named, 0, budget)
                .iter()
                .all(|value| {
                    arms.iter().any(|arm| {
                        arm.guard.is_none()
                            && covers_constructor(&arm.pattern, value, names.as_deref(), budget)
                    })
                })
        })
        .map(|(name, _)| name.as_str())
        .collect()
}

fn constructor_values(
    name: &str,
    fields: &[Type],
    resolve_named: &dyn Fn(&Type) -> Type,
    depth: usize,
    budget: &CoverageBudget,
) -> Vec<TupleSlotValue> {
    product_values(fields.iter(), resolve_named, depth, budget, |values| {
        TupleSlotValue::Variant(name.to_owned(), values)
    })
}

fn product_values<'a>(
    fields: impl ExactSizeIterator<Item = &'a Type>,
    resolve_named: &dyn Fn(&Type) -> Type,
    depth: usize,
    budget: &CoverageBudget,
    wrap: impl Fn(Vec<TupleSlotValue>) -> TupleSlotValue,
) -> Vec<TupleSlotValue> {
    let width = fields.len();
    if !budget.spend(1) {
        return vec![TupleSlotValue::Unknown];
    }
    let mut products = vec![Vec::new()];
    for ty in fields {
        let values = nested_values(ty, resolve_named, depth + 1, budget);
        let product_size = products.len().saturating_mul(values.len());
        if product_size > 256 || !budget.spend(product_size.saturating_mul(width)) {
            return vec![TupleSlotValue::Unknown];
        }
        products = products
            .into_iter()
            .flat_map(|product| {
                values.iter().map(move |value| {
                    let mut product = product.clone();
                    product.push(value.clone());
                    product
                })
            })
            .collect();
    }
    products.into_iter().map(wrap).collect()
}

fn nested_values(
    ty: &Type,
    resolve_named: &dyn Fn(&Type) -> Type,
    depth: usize,
    budget: &CoverageBudget,
) -> Vec<TupleSlotValue> {
    if depth >= 16 || !budget.spend(1) {
        return vec![TupleSlotValue::Unknown];
    }
    let resolved = resolve_named(ty);
    match &resolved {
        Type::Tuple(items) => {
            return product_values(items.iter(), resolve_named, depth, budget, TupleSlotValue::Tuple);
        }
        Type::Record(fields) => {
            return product_values(fields.iter().map(|(_, ty)| ty), resolve_named, depth, budget, |values| {
                TupleSlotValue::Record(fields.iter().map(|(name, _)| name.clone()).zip(values).collect())
            });
        }
        _ => {}
    }
    if let Type::Union { variants, .. } = &resolved {
        let values: Vec<_> = variants
            .iter()
            .flat_map(|(name, fields)| {
                constructor_values(name, fields, resolve_named, depth, budget)
            })
            .take(257)
            .collect();
        return if values.len() > 256 {
            vec![TupleSlotValue::Unknown]
        } else {
            values
        };
    }
    finite_values_for_type(&resolved, resolve_named, budget)
        .unwrap_or_else(|| vec![TupleSlotValue::Unknown])
}

/// Check that all `required` variant names are covered, returning a diagnostic if not.
fn check_required_variants<T>(
    type_name: &str,
    required: &[&str],
    arms: &[MatchArm<T>],
    span: Span,
    budget: &CoverageBudget,
) -> Option<Diagnostic> {
    let variants = required
        .iter()
        .map(|name| {
            let fields = if *name == "Value" {
                vec![Type::Unknown]
            } else {
                Vec::new()
            };
            ((*name).to_owned(), fields)
        })
        .collect::<Vec<_>>();
    let covered = covered_variant_names(arms, &variants, &Type::clone, budget, &|_| None);
    let missing: Vec<&&str> = required.iter().filter(|r| !covered.contains(**r)).collect();
    if missing.is_empty() {
        return None;
    }
    let missing_str = missing
        .iter()
        .map(|s| format!("`{s}`"))
        .collect::<Vec<_>>()
        .join(" and ");
    Some(
        Diagnostic::error(
            format!("non-exhaustive match on `{type_name}`: missing {missing_str}"),
            span,
        )
        .with_label("not all cases covered")
        .with_help("add match arms for the missing cases")
        .with_error_code(ErrorCode::NonExhaustiveMatch),
    )
}

/// Check match exhaustiveness for a given subject type and arms.
///
/// `resolve_named` resolves `Type::Named` to its concrete definition.
/// Returns diagnostics for any missing patterns.
#[allow(clippy::cognitive_complexity)]
#[allow(clippy::too_many_lines)]
pub fn check_match_exhaustiveness<T>(
    subject_ty: &Type,
    arms: &[MatchArm<T>],
    span: Span,
    resolve_named: &dyn Fn(&Type) -> Type,
    field_names: &FieldNames<'_>,
) -> Vec<Diagnostic> {
    // Resolve Named types to their actual definitions.
    let resolved_ty;
    let subject_ty = match subject_ty {
        Type::Named(_) => {
            resolved_ty = resolve_named(subject_ty);
            &resolved_ty
        }
        _ => subject_ty,
    };

    let has_catch_all = arms.iter().any(|arm| {
        arm.guard.is_none()
            && matches!(
                arm.pattern.kind,
                PatternKind::Wildcard | PatternKind::Binding(_)
            )
    });

    if has_catch_all {
        return vec![];
    }

    let mut diagnostics = Vec::new();
    let budget = CoverageBudget(Cell::new(16_384));

    // Union types: check all variants covered
    if let Type::Union { name, .. } = subject_ty {
        let mut missing = missing_variants(subject_ty, arms, resolve_named, field_names);
        missing.sort_unstable();
        if !missing.is_empty() {
            let missing_str = missing
                .iter()
                .map(|s| format!("`{s}`"))
                .collect::<Vec<_>>()
                .join(", ");
            diagnostics.push(
                Diagnostic::error(
                    format!("non-exhaustive match on `{name}`: missing {missing_str}"),
                    span,
                )
                .with_label("not all variants covered")
                .with_help("add match arms for the missing variants, or add a `_ ->` catch-all")
                .with_error_code(ErrorCode::NonExhaustiveMatch),
            );
        }
    }

    // String literal unions: check all string variants covered
    if let Some(string_variants) = subject_ty.as_string_literal_variants() {
        let variant_set: HashSet<&str> = string_variants.into_iter().collect();
        let mut covered: HashSet<&str> = HashSet::new();
        for arm in arms {
            if arm.guard.is_none()
                && let PatternKind::Literal(LiteralPattern::String(s)) = &arm.pattern.kind
            {
                covered.insert(s.as_str());
            }
        }
        let mut missing: Vec<_> = variant_set.difference(&covered).collect();
        missing.sort_unstable();
        if !missing.is_empty() {
            let type_name = subject_ty.to_string();
            let missing_str = missing
                .iter()
                .map(|s| format!("`\"{s}\"`"))
                .collect::<Vec<_>>()
                .join(", ");
            diagnostics.push(
                Diagnostic::error(
                    format!("non-exhaustive match on `{type_name}`: missing {missing_str}"),
                    span,
                )
                .with_label("not all variants covered")
                .with_help("add match arms for the missing variants, or add a `_ ->` catch-all")
                .with_error_code(ErrorCode::NonExhaustiveMatch),
            );
        }
    }

    // Settable: check Value, Clear, Unchanged covered
    if subject_ty.is_settable()
        && let Some(diag) = check_required_variants(
            "Settable",
            &["Value", "Clear", "Unchanged"],
            arms,
            span,
            &budget,
        )
    {
        diagnostics.push(diag);
    }

    // Array: check empty + non-empty covered
    if matches!(subject_ty, Type::Array(_)) {
        let mut has_empty = false;
        let mut has_nonempty_rest = false;
        for arm in arms {
            if arm.guard.is_some() {
                continue;
            }
            if let PatternKind::Array { elements, rest } = &arm.pattern.kind {
                if elements.is_empty() && rest.is_none() {
                    has_empty = true;
                }
                if rest.is_some() {
                    has_nonempty_rest = true;
                }
            }
        }
        let has_any_array_pattern = arms
            .iter()
            .any(|a| matches!(a.pattern.kind, PatternKind::Array { .. }));
        if has_any_array_pattern && !(has_empty && has_nonempty_rest) {
            let missing = match (has_empty, has_nonempty_rest) {
                (false, false) => "empty array `[]` and non-empty array `[_, .._]`",
                (false, true) => "empty array `[]`",
                (true, false) => "non-empty array `[_, .._]`",
                _ => unreachable!(),
            };
            diagnostics.push(
                Diagnostic::error(
                    format!("non-exhaustive match on array: missing {missing}"),
                    span,
                )
                .with_label("not all cases covered")
                .with_help(
                    "add match arms for both `[]` and `[_, ..rest]`, or add a `_ ->` catch-all",
                )
                .with_error_code(ErrorCode::NonExhaustiveMatch),
            );
        }
    }

    // Bool: check true/false covered
    if matches!(subject_ty, Type::Bool) {
        let mut has_true = false;
        let mut has_false = false;
        for arm in arms {
            if arm.guard.is_none()
                && let PatternKind::Literal(LiteralPattern::Bool(b)) = &arm.pattern.kind
            {
                if *b {
                    has_true = true;
                } else {
                    has_false = true;
                }
            }
        }
        if !has_true || !has_false {
            let missing = match (has_true, has_false) {
                (true, false) => "`false`",
                (false, true) => "`true`",
                _ => "`true` and `false`",
            };
            diagnostics.push(
                Diagnostic::error(
                    format!("non-exhaustive match on `boolean`: missing {missing}"),
                    span,
                )
                .with_label("not all cases covered")
                .with_help("add match arms for both `true` and `false`")
                .with_error_code(ErrorCode::NonExhaustiveMatch),
            );
        }
    }

    // Number/String: require catch-all (infinite values)
    if matches!(subject_ty, Type::Number) {
        diagnostics.push(
            Diagnostic::error(
                "non-exhaustive match on `number`: cannot cover all values without a catch-all",
                span,
            )
            .with_label("number type has infinite values")
            .with_help("add a `_ ->` catch-all arm")
            .with_error_code(ErrorCode::NonExhaustiveMatch),
        );
    }
    if matches!(subject_ty, Type::String) {
        diagnostics.push(
            Diagnostic::error(
                "non-exhaustive match on `string`: cannot cover all values without a catch-all",
                span,
            )
            .with_label("string type has infinite values")
            .with_help("add a `_ ->` catch-all arm")
            .with_error_code(ErrorCode::NonExhaustiveMatch),
        );
    }

    // Tuple: check product space exhaustiveness
    if let Type::Tuple(elem_types) = subject_ty
        && !check_tuple_exhaustiveness(elem_types, arms, resolve_named, &budget)
    {
        diagnostics.push(
            Diagnostic::error(
                "non-exhaustive match on tuple: not all combinations are covered",
                span,
            )
            .with_label("not all cases covered")
            .with_help("add match arms for the missing combinations, or add a `_ ->` catch-all")
            .with_error_code(ErrorCode::NonExhaustiveMatch),
        );
    }

    if let Type::Record(fields) = subject_ty {
        let constrained = fields.iter().map(|(name, ty)| {
            let unrestricted = arms.iter().filter(|arm| arm.guard.is_none()).all(|arm| {
                matches!(&arm.pattern.kind, PatternKind::Record { fields }
                    if fields.iter().find(|(field, _)| field == name)
                        .is_none_or(|(_, pattern)| irrefutable(pattern)))
            });
            (name.clone(), if unrestricted { Type::Unknown } else { ty.clone() })
        }).collect::<Vec<_>>();
        let values = nested_values(&Type::Record(constrained), resolve_named, 0, &budget);
        if !values.iter().all(|value| arms.iter().any(|arm| {
            arm.guard.is_none() && pattern_covers_value(&arm.pattern, value, &budget)
        })) {
            diagnostics.push(
                Diagnostic::error("non-exhaustive match on record: not all field combinations are covered", span)
                    .with_label("not all cases covered")
                    .with_help("add match arms for the missing field combinations, or add a `_ ->` catch-all")
                    .with_error_code(ErrorCode::NonExhaustiveMatch),
            );
        }
    }

    diagnostics
}

fn check_tuple_exhaustiveness<T>(
    elem_types: &[Type],
    arms: &[MatchArm<T>],
    resolve_named: &dyn Fn(&Type) -> Type,
    budget: &CoverageBudget,
) -> bool {
    // Check for tuple-of-all-wildcards catch-all (top-level wildcard/binding
    // already handled by the caller's early return).
    let has_tuple_catchall = arms.iter().any(|arm| {
        if arm.guard.is_some() {
            return false;
        }
        matches!(&arm.pattern.kind, PatternKind::Tuple(patterns)
            if patterns.iter().all(|p| matches!(p.kind, PatternKind::Wildcard | PatternKind::Binding(_))))
    });
    if has_tuple_catchall {
        return true;
    }

    // Collect the possible values for each position; return false if any is unbounded
    let possible: Vec<Vec<TupleSlotValue>> = match elem_types
        .iter()
        .enumerate()
        .map(|(index, ty)| {
            let unconstrained = arms.iter().filter(|arm| arm.guard.is_none()).all(|arm| {
                matches!(&arm.pattern.kind, PatternKind::Tuple(patterns)
                    if patterns.get(index).is_some_and(irrefutable))
            });
            if unconstrained {
                Some(vec![TupleSlotValue::Unknown])
            } else {
                finite_values_for_type(ty, resolve_named, budget)
            }
        })
        .collect::<Option<Vec<_>>>()
    {
        Some(p) => p,
        None => return false,
    };
    let combinations = possible
        .iter()
        .try_fold(1usize, |total, values| total.checked_mul(values.len()));
    if !combinations.is_some_and(|count| budget.spend(count)) {
        return false;
    }

    // Generate all combinations (product space) and check each is covered
    let mut combo: Vec<usize> = vec![0; elem_types.len()];
    loop {
        // Check if this combination is covered by some arm
        let covered = arms.iter().any(|arm| {
            if arm.guard.is_some() {
                return false;
            }
            match &arm.pattern.kind {
                PatternKind::Tuple(patterns) if patterns.len() == elem_types.len() => patterns
                    .iter()
                    .enumerate()
                    .all(|(i, pat)| pattern_covers_value(pat, &possible[i][combo[i]], budget)),
                PatternKind::Wildcard | PatternKind::Binding(_) => true,
                _ => false,
            }
        });
        if !covered {
            return false;
        }

        // Advance to next combination
        let mut pos = elem_types.len();
        loop {
            if pos == 0 {
                return true; // all combinations checked
            }
            pos -= 1;
            combo[pos] += 1;
            if combo[pos] < possible[pos].len() {
                break;
            }
            combo[pos] = 0;
        }
    }
}

/// Returns the finite set of values for a type, or None if unbounded.
fn finite_values_for_type(
    ty: &Type,
    resolve_named: &dyn Fn(&Type) -> Type,
    budget: &CoverageBudget,
) -> Option<Vec<TupleSlotValue>> {
    if !budget.spend(1) {
        return None;
    }
    // Resolve named types
    let resolved;
    let ty = if matches!(ty, Type::Named(_)) {
        resolved = resolve_named(ty);
        &resolved
    } else {
        ty
    };

    match ty {
        Type::Bool => Some(vec![
            TupleSlotValue::Bool(true),
            TupleSlotValue::Bool(false),
        ]),
        Type::Union { .. } | Type::Tuple(_) | Type::Record(_) => {
            Some(nested_values(ty, resolve_named, 0, budget))
        }
        _ if ty.is_string_literal_union() => {
            let variants = ty.as_string_literal_variants().unwrap();
            Some(
                variants
                    .into_iter()
                    .map(|s| TupleSlotValue::StringLiteral(s.to_string()))
                    .collect(),
            )
        }
        _ => None, // number, string, etc. are unbounded
    }
}

/// Check if a pattern covers a specific value from the product space.
fn pattern_covers_value(
    pattern: &Pattern,
    value: &TupleSlotValue,
    budget: &CoverageBudget,
) -> bool {
    if !budget.spend(1) {
        return false;
    }
    if irrefutable(pattern) {
        return true;
    }
    match &pattern.kind {
        PatternKind::Wildcard | PatternKind::Binding(_) => true,
        PatternKind::Literal(LiteralPattern::Bool(b)) => {
            matches!(value, TupleSlotValue::Bool(v) if v == b)
        }
        PatternKind::Literal(LiteralPattern::String(s)) => {
            matches!(value, TupleSlotValue::StringLiteral(v) if v == s)
        }
        PatternKind::Tuple(patterns) => {
            matches!(value, TupleSlotValue::Tuple(values) if patterns.len() == values.len()
                && patterns.iter().zip(values).all(|(p, v)| pattern_covers_value(p, v, budget)))
        }
        PatternKind::Record { fields } => {
            matches!(value, TupleSlotValue::Record(values) if fields.iter().all(|(key, p)| {
                values.iter().find(|(name, _)| name == key)
                    .is_some_and(|(_, v)| pattern_covers_value(p, v, budget))
            }))
        }
        PatternKind::Variant { name, fields } => {
            let TupleSlotValue::Variant(value_name, values) = value else {
                return false;
            };
            if name != value_name {
                return false;
            }
            match fields {
                crate::parser::ast::VariantPatternFields::Positional(patterns) => {
                    patterns.len() == values.len()
                        && patterns
                            .iter()
                            .zip(values)
                            .all(|(pattern, value)| pattern_covers_value(pattern, value, budget))
                }
                crate::parser::ast::VariantPatternFields::Named(fields) => {
                    fields.iter().all(|(_, pattern)| irrefutable(pattern))
                }
            }
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::checker::Checker;
    use crate::parser::Parser;

    #[test]
    fn standalone_record_exhaustiveness_checks_literals_and_guards() {
        for tail in ["", ", { active: false } when false -> 0"] {
            let diagnostics = check(&format!(
                "type Row = {{ active: boolean }}\nfn f(x: Row) {{ match x {{ {{ active: true }} -> 1{tail} }} }}"
            ));
            assert!(has_error(&diagnostics, ErrorCode::NonExhaustiveMatch), "{diagnostics:?}");
        }
        for arms in ["{ active: true } -> 1, { active: false } -> 0", "{ active } -> 1"] {
            let diagnostics = check(&format!(
                "type Row = {{ active: boolean, ignored: number }}\nfn f(x: Row) {{ match x {{ {arms} }} }}"
            ));
            assert!(!has_error_containing(&diagnostics, ""), "{diagnostics:?}");
        }
    }

    #[test]
    fn constructor_exhaustiveness_skips_unrestricted_nested_products() {
        for tail in ["_", "(_, _, _, _, _, _, _, _)"] {
            let diagnostics = check(&format!(
                "type Flag = Flag(boolean, (boolean, boolean, boolean, boolean, boolean, boolean, boolean, boolean))\n\
                 fn f(x: Flag) {{ match x {{ Flag(true, {tail}) -> 1, Flag(false, {tail}) -> 0 }} }}"
            ));
            assert!(!has_error_containing(&diagnostics, ""), "{diagnostics:?}");
        }
    }

    #[test]
    fn nested_record_and_tuple_partitions_require_every_unguarded_case() {
        for (ty, yes, no) in [
            ("(boolean, number)", "(true, _)", "(false, _)"),
            ("Row", "{ data: (true, _), n }", "{ n, data: (false, _) }"),
        ] {
            for guard in ["", " when false"] {
                let source = format!(
                    "type Row = {{ n: number, data: (boolean, number) }}\n\
                     fn f(x: Option<{ty}>) {{ match x {{ Some({yes}) -> 1, Some({no}){guard} -> 2, None -> 0 }} }}"
                );
                let diagnostics = check(&source);
                if guard.is_empty() {
                    assert!(!has_error_containing(&diagnostics, ""), "{diagnostics:?}");
                } else {
                    assert!(has_error(&diagnostics, ErrorCode::NonExhaustiveMatch), "{source}: {diagnostics:?}");
                }
            }
        }
    }

    #[test]
    fn unconstrained_large_tuple_positions_are_not_enumerated() {
        let diagnostics = check(
            "type Flag = Flag(boolean, boolean, boolean, boolean, boolean, boolean, boolean, boolean)\n\
             fn f(x: (boolean, Flag, Flag, Flag, Flag, Flag)) { match x { \
             (true, _, _, _, _, _) -> 1, (false, _, _, _, _, _) -> 0 } }",
        );
        assert!(!has_error_containing(&diagnostics, ""), "{diagnostics:?}");
    }

    #[test]
    fn coverage_budget_bounds_constrained_outer_product() {
        let diagnostics = check(
            "type Flag = Flag(boolean, boolean, boolean, boolean, boolean, boolean, boolean, boolean)\n\
             fn f(x: (Flag, Flag, Flag, Flag, Flag)) { match x { \
             (Flag(true, _, _, _, _, _, _, _), _, _, _, _) -> 1, \
             (_, Flag(true, _, _, _, _, _, _, _), _, _, _) -> 2, \
             (_, _, Flag(true, _, _, _, _, _, _, _), _, _) -> 3, \
             (_, _, _, Flag(true, _, _, _, _, _, _, _), _) -> 4, \
             (_, _, _, _, Flag(true, _, _, _, _, _, _, _)) -> 5 } }",
        );
        assert!(has_error(&diagnostics, ErrorCode::NonExhaustiveMatch));
    }

    #[test]
    fn unknown_payload_accepts_irrefutable_destructuring() {
        for source in [
            "type Id = Id(number)\ntype Status = Confirmed { id: Id } | Pending\nfn f(x: Status) { match x { Confirmed { id: Id(n) } -> n, Pending -> 0 } }",
            "type Flag = | Enabled { on: boolean, n: number } | Empty\nfn f(x: Flag) { match x { Empty -> 0, Enabled { n, on: true } -> n, Enabled { on: false, n } -> 0 } }",
            "fn f(x: Option<Array<number>>) { match x { Some([..xs]) -> 1, None -> 0 } }",
            "fn f(x: Option<(number, number)>) { match x { Some((a, b)) -> a, None -> 0 } }",
            "type Pair = { a: number, b: (number, number) }\nfn f(x: Option<Pair>) { match x { Some({ a, b: (b, c) }) -> a, None -> 0 } }",
        ] {
            let diagnostics = check(source);
            assert!(!has_error_containing(&diagnostics, ""), "{diagnostics:?}");
        }
        let diagnostics = check(
            "fn f(x: Option<(number, number)>) { match x { Some((0, b)) -> b, None -> 0 } }",
        );
        assert!(has_error(&diagnostics, ErrorCode::NonExhaustiveMatch));
        let diagnostics = check(
            "type Flag = | Enabled { on: boolean, n: number } | Empty\nfn f(x: Flag) { match x { Empty -> 0, Enabled { n, on: true } -> n } }",
        );
        assert!(has_error(&diagnostics, ErrorCode::NonExhaustiveMatch));
        for pattern in ["[]", "[head, ..tail]"] {
            let diagnostics = check(&format!(
                "fn f(x: Option<Array<number>>) {{ match x {{ Some({pattern}) -> 1, None -> 0 }} }}"
            ));
            assert!(has_error(&diagnostics, ErrorCode::NonExhaustiveMatch));
        }
    }

    #[test]
    fn recursive_constructor_expansion_is_bounded() {
        let ty = Type::Union {
            name: "Tree".to_owned(),
            variants: vec![
                ("Branch".to_owned(), vec![Type::Named("Tree".to_owned()); 2]),
                ("Leaf".to_owned(), vec![]),
            ],
        };
        let budget = CoverageBudget(Cell::new(1024));
        let values = nested_values(&ty, &|_| ty.clone(), 0, &budget);
        assert!(!values.is_empty());
        assert!(budget.0.get() < 1024);
        let diagnostics = check(
            "type Chain = Next(Chain) | End\n\
             fn f(x: Chain) { match x { Next(_) -> 1, End -> 0 } }",
        );
        assert!(!has_error_containing(&diagnostics, ""), "{diagnostics:?}");
    }

    #[test]
    fn binary_recursive_constructor_catchalls_precede_expansion() {
        for arms in [
            "Branch(_, _) -> 1, Leaf -> 0",
            "Branch(Leaf, _) -> 2, Branch(_, _) -> 1, Leaf -> 0",
            "Branch(_, _) when false -> 2, Branch(_, _) -> 1, Leaf -> 0",
            "Leaf -> 0, Branch(_, _) -> 1",
        ] {
            let source = format!(
                "type Tree = Branch(Tree, Tree) | Leaf\n\
                 fn f(x: Tree) {{ match x {{ {arms} }} }}"
            );
            let diagnostics = check(&source);
            assert!(!has_error_containing(&diagnostics, ""), "{diagnostics:?}");
        }
        for arms in [
            "Branch(Leaf, _) -> 1, Leaf -> 0",
            "Branch(_, _) when false -> 1, Leaf -> 0",
            "Branch(_, _) -> 1",
        ] {
            let source = format!(
                "type Tree = Branch(Tree, Tree) | Leaf\n\
                 fn f(x: Tree) {{ match x {{ {arms} }} }}"
            );
            assert!(has_error(&check(&source), ErrorCode::NonExhaustiveMatch));
        }
    }

    #[test]
    fn repeated_restrictive_arms_share_constructor_enumeration() {
        let repeated = "Some(true) -> 1, ".repeat(128);
        let source = format!(
            "fn f(x: Option<boolean>) {{ match x {{ \
             {repeated} Some(false) -> 0, None -> 0 }} }}"
        );
        let diagnostics = check(&source);
        assert!(!has_error_containing(&diagnostics, ""), "{diagnostics:?}");
    }

    fn check(source: &str) -> Vec<Diagnostic> {
        let program = Parser::new(source)
            .parse_program()
            .expect("parse should succeed");
        Checker::new().check(&program)
    }

    fn has_error(diagnostics: &[Diagnostic], code: ErrorCode) -> bool {
        diagnostics
            .iter()
            .any(|d| d.code.as_deref() == Some(code.code()))
    }

    fn has_error_containing(diagnostics: &[Diagnostic], text: &str) -> bool {
        diagnostics
            .iter()
            .any(|d| d.severity == crate::diagnostic::Severity::Error && d.message.contains(text))
    }
    #[test]
    fn nested_boolean_payload_coverage() {
        for source in [
            "fn f(x: Option<boolean>) { match x { Some(true) -> 1, Some(false) -> 2, None -> 0 } }",
            "type Inner = On(boolean) | Off\nfn f(x: Option<Inner>) { match x { Some(On(true)) -> 1, Some(On(false)) -> 2, Some(Off) -> 3, None -> 0 } }",
            "type Flag = On(boolean) | Off\nfn f(x: (Flag, boolean)) { match x { (On(true), _) -> 1, (On(false), _) -> 2, (Off, _) -> 0 } }",
        ] {
            let diagnostics = check(source);
            assert!(!has_error_containing(&diagnostics, ""), "{diagnostics:?}");
        }
    }

    #[test]
    fn restrictive_and_guarded_payloads_leave_missing_cases() {
        for source in [
            "fn f(x: Option<boolean>) { match x { Some(true) -> 1, None -> 0 } }",
            "fn f(x: Option<boolean>) { match x { Some(true) -> 1, Some(false) when false -> 2, None -> 0 } }",
            "type Inner = On(boolean) | Off\nfn f(x: Option<Inner>) { match x { Some(On(true)) -> 1, Some(Off) -> 3, None -> 0 } }",
            "type Flag = On(boolean) | Off\nfn f(x: (Flag, boolean)) { match x { (On(true), _) -> 1, (Off, _) -> 0 } }",
        ] {
            assert!(has_error(&check(source), ErrorCode::NonExhaustiveMatch));
        }
    }

    // ── Exhaustive matches (no errors) ─────────────────────────

    #[test]
    fn wildcard_is_exhaustive() {
        let diags = check(
            r#"
const x = match 42 {
    1 -> "one",
    _ -> "other",
}
"#,
        );
        assert!(!has_error(&diags, ErrorCode::NonExhaustiveMatch));
    }

    #[test]
    fn binding_is_exhaustive() {
        let diags = check(
            r#"
const x = match 42 {
    n -> n + 1,
}
"#,
        );
        assert!(!has_error(&diags, ErrorCode::NonExhaustiveMatch));
    }

    #[test]
    fn bool_both_branches_exhaustive() {
        let diags = check(
            r#"
const x: boolean = true
const y = match x {
    true -> "yes",
    false -> "no",
}
"#,
        );
        assert!(!has_error(&diags, ErrorCode::NonExhaustiveMatch));
    }

    #[test]
    fn union_all_variants_exhaustive() {
        let diags = check(
            r#"
type Color = | Red | Green | Blue
fn _f(c: Color): string {
    match c {
        Red -> "r",
        Green -> "g",
        Blue -> "b",
    }
}
"#,
        );
        assert!(!has_error(&diags, ErrorCode::NonExhaustiveMatch));
    }

    #[test]
    fn option_both_variants_exhaustive() {
        let diags = check(
            r#"
fn _f(x: Option<number>): number {
    match x {
        Some(n) -> n,
        None -> 0,
    }
}
"#,
        );
        assert!(!has_error(&diags, ErrorCode::NonExhaustiveMatch));
    }

    #[test]
    fn string_literal_union_all_variants() {
        let diags = check(
            r#"
type Method = "GET" | "POST" | "PUT"
fn _f(m: Method): string {
    match m {
        "GET" -> "get",
        "POST" -> "post",
        "PUT" -> "put",
    }
}
"#,
        );
        assert!(!has_error(&diags, ErrorCode::NonExhaustiveMatch));
    }

    #[test]
    fn array_empty_and_nonempty_exhaustive() {
        let diags = check(
            r#"
fn _f(xs: Array<number>): number {
    match xs {
        [] -> 0,
        [first, ..rest] -> first,
    }
}
"#,
        );
        assert!(!has_error(&diags, ErrorCode::NonExhaustiveMatch));
    }

    // ── Non-exhaustive matches (errors expected) ───────────────

    #[test]
    fn bool_missing_false() {
        let diags = check(
            r#"
const x: boolean = true
const y = match x {
    true -> "yes",
}
"#,
        );
        assert!(has_error_containing(&diags, "non-exhaustive"));
    }

    #[test]
    fn union_missing_variant() {
        let diags = check(
            r#"
type Color = | Red | Green | Blue
fn _f(c: Color): string {
    match c {
        Red -> "r",
        Green -> "g",
    }
}
"#,
        );
        assert!(has_error(&diags, ErrorCode::NonExhaustiveMatch));
    }

    #[test]
    fn number_without_catchall() {
        let diags = check(
            r#"
const x = match 42 {
    1 -> "one",
    2 -> "two",
}
"#,
        );
        assert!(has_error(&diags, ErrorCode::NonExhaustiveMatch));
    }

    #[test]
    fn string_without_catchall() {
        let diags = check(
            r#"
const x: string = "hello"
const y = match x {
    "hello" -> 1,
    "world" -> 2,
}
"#,
        );
        assert!(has_error(&diags, ErrorCode::NonExhaustiveMatch));
    }

    #[test]
    fn string_literal_union_missing_variant() {
        let diags = check(
            r#"
type Method = "GET" | "POST" | "PUT" | "DELETE"
fn _f(m: Method): string {
    match m {
        "GET" -> "get",
        "POST" -> "post",
    }
}
"#,
        );
        assert!(has_error(&diags, ErrorCode::NonExhaustiveMatch));
    }

    #[test]
    fn string_literal_union_with_wildcard() {
        let diags = check(
            r#"
type Status = "ok" | "error" | "pending"
fn _f(s: Status): number {
    match s {
        "ok" -> 1,
        _ -> 0,
    }
}
"#,
        );
        assert!(!has_error(&diags, ErrorCode::NonExhaustiveMatch));
    }

    #[test]
    fn array_missing_empty_case() {
        let diags = check(
            r#"
fn _f(xs: Array<number>): number {
    match xs {
        [first, ..rest] -> first,
    }
}
"#,
        );
        assert!(has_error(&diags, ErrorCode::NonExhaustiveMatch));
    }

    #[test]
    fn array_missing_nonempty_case() {
        let diags = check(
            r#"
fn _f(xs: Array<number>): number {
    match xs {
        [] -> 0,
    }
}
"#,
        );
        assert!(has_error(&diags, ErrorCode::NonExhaustiveMatch));
    }

    // ── Tuple exhaustiveness ───────────────────────────────────

    #[test]
    fn tuple_bool_bool_exhaustive() {
        let diags = check(
            r#"
const x: (boolean, boolean) = (true, false)
const y = match x {
    (true, true) -> 1,
    (true, false) -> 2,
    (false, true) -> 3,
    (false, false) -> 4,
}
"#,
        );
        assert!(!has_error(&diags, ErrorCode::NonExhaustiveMatch));
    }

    #[test]
    fn tuple_bool_bool_missing_combination() {
        let diags = check(
            r#"
const x: (boolean, boolean) = (true, false)
const y = match x {
    (true, true) -> 1,
    (true, false) -> 2,
    (false, true) -> 3,
}
"#,
        );
        assert!(has_error(&diags, ErrorCode::NonExhaustiveMatch));
    }

    #[test]
    fn tuple_with_unbounded_needs_catchall() {
        let diags = check(
            r#"
const x: (number, boolean) = (1, true)
const y = match x {
    (1, true) -> 1,
    (2, false) -> 2,
}
"#,
        );
        assert!(has_error(&diags, ErrorCode::NonExhaustiveMatch));
    }

    #[test]
    fn tuple_wildcard_exhaustive() {
        let diags = check(
            r#"
const x: (number, boolean) = (1, true)
const y = match x {
    _ -> 0,
}
"#,
        );
        assert!(!has_error(&diags, ErrorCode::NonExhaustiveMatch));
    }
}
