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
    Null,
    Variant(String, Vec<Self>, Option<std::sync::Arc<[String]>>),
    Tuple(Vec<Self>),
    Array(Vec<Self>),
    UnknownArray,
    Record(Vec<(String, Self)>),
    Unknown,
    StringLiteral(String),
    NumberLiteral(String),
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
    let coverage = Coverage {
        resolve_named,
        field_names,
        budget: &CoverageBudget(Cell::new(16_384)),
    };
    let covered = covered_variant_names(name, arms, variants, &coverage);
    variants
        .iter()
        .filter(|(variant, _)| !covered.contains(variant.as_str()))
        .map(|(variant, _)| variant.clone())
        .collect()
}

struct Coverage<'a> {
    resolve_named: &'a dyn Fn(&Type) -> Type,
    field_names: &'a FieldNames<'a>,
    budget: &'a CoverageBudget,
}

/// Collect variant names covered by unguarded arms.
fn covered_variant_names<'a, T>(
    owner: &str,
    arms: &[MatchArm<T>],
    variants: &'a [(String, Vec<Type>)],
    coverage: &Coverage<'_>,
) -> HashSet<&'a str> {
    let patterns = arms
        .iter()
        .filter(|arm| arm.guard.is_none())
        .map(|arm| &arm.pattern)
        .collect::<Vec<_>>();
    variants
        .iter()
        .filter(|(name, fields)| {
            coverage
                .constructor_values(owner, name, fields, &patterns, 0)
                .iter()
                .all(|value| {
                    patterns
                        .iter()
                        .any(|pattern| pattern_covers_value(pattern, value, coverage.budget))
                })
        })
        .map(|(name, _)| name.as_str())
        .collect()
}

impl Coverage<'_> {
    fn constructor_values(
        &self,
        owner: &str,
        name: &str,
        fields: &[Type],
        patterns: &[&Pattern],
        depth: usize,
    ) -> Vec<TupleSlotValue> {
        let names = (self.field_names)(owner, name).map(std::sync::Arc::<[String]>::from);
        // A nested wildcard may cover only one combination of sibling fields.
        if depth == 0
            && patterns.iter().any(|pattern| {
                let PatternKind::Variant {
                    name: variant,
                    fields: payload,
                } = &pattern.kind
                else {
                    return false;
                };
                variant.rsplit('.').next().unwrap_or(variant) == name
                    && match payload {
                        crate::parser::ast::VariantPatternFields::Positional(patterns) => {
                            patterns.len() == fields.len() && patterns.iter().all(irrefutable)
                        }
                        crate::parser::ast::VariantPatternFields::Named(patterns) => {
                            patterns.iter().all(|(_, pattern)| irrefutable(pattern))
                        }
                    }
            })
        {
            return vec![TupleSlotValue::Variant(
                name.to_owned(),
                vec![TupleSlotValue::Unknown; fields.len()],
                names,
            )];
        }
        let inputs = fields.iter().enumerate().map(|(index, ty)| {
            let constraints = patterns
                .iter()
                .filter_map(|pattern| {
                    let PatternKind::Variant {
                        name: variant,
                        fields,
                    } = &pattern.kind
                    else {
                        return None;
                    };
                    if variant.rsplit('.').next().unwrap_or(variant) != name {
                        return None;
                    }
                    match fields {
                        crate::parser::ast::VariantPatternFields::Positional(fields) => {
                            fields.get(index)
                        }
                        crate::parser::ast::VariantPatternFields::Named(fields) => {
                            let label = names.as_ref()?.get(index)?;
                            fields
                                .iter()
                                .find(|(name, _)| name == label)
                                .map(|(_, pattern)| pattern)
                        }
                    }
                })
                .collect::<Vec<_>>();
            (ty, constraints)
        });
        self.product_values(inputs, depth, |values| {
            TupleSlotValue::Variant(name.to_owned(), values, names.clone())
        })
    }

    fn product_values<'a, 'p>(
        &self,
        fields: impl ExactSizeIterator<Item = (&'a Type, Vec<&'p Pattern>)>,
        depth: usize,
        wrap: impl Fn(Vec<TupleSlotValue>) -> TupleSlotValue,
    ) -> Vec<TupleSlotValue> {
        let width = fields.len();
        if !self.budget.spend(1) {
            return vec![TupleSlotValue::Unknown];
        }
        let mut products = vec![Vec::new()];
        for (ty, patterns) in fields {
            let values = self.nested_values(ty, &patterns, depth + 1);
            let product_size = products.len().saturating_mul(values.len());
            if product_size > 256 || !self.budget.spend(product_size.saturating_mul(width)) {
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

    fn nested_values(&self, ty: &Type, patterns: &[&Pattern], depth: usize) -> Vec<TupleSlotValue> {
        if depth >= 16
            || !self.budget.spend(1)
            || patterns.iter().all(|pattern| irrefutable(pattern))
        {
            return vec![TupleSlotValue::Unknown];
        }
        let resolved = (self.resolve_named)(ty);
        match &resolved {
            Type::Null => vec![TupleSlotValue::Null],
            Type::TsUnion(members) => {
                let mut values = Vec::new();
                for member in members {
                    values.extend(self.nested_values(member, patterns, depth + 1));
                    if values.len() > 256 {
                        return vec![TupleSlotValue::Unknown];
                    }
                }
                values
            }
            Type::Array(inner) => {
                // Beyond the longest prefix, every rest pattern behaves identically.
                // One extra length also witnesses the gap after all exact patterns.
                let longest = patterns
                    .iter()
                    .filter_map(|pattern| match &pattern.kind {
                        PatternKind::Array { elements, .. } => Some(elements.len()),
                        _ => None,
                    })
                    .max()
                    .unwrap_or(0);
                let mut values = Vec::new();
                for length in 0..=longest.saturating_add(1) {
                    let inputs = (0..length).map(|index| {
                        let constraints = patterns
                            .iter()
                            .filter_map(|pattern| match &pattern.kind {
                                PatternKind::Array { elements, rest }
                                    if elements.len() == length
                                        || (rest.is_some() && elements.len() <= length) =>
                                {
                                    elements.get(index)
                                }
                                _ => None,
                            })
                            .collect();
                        (inner.as_ref(), constraints)
                    });
                    values.extend(self.product_values(inputs, depth, TupleSlotValue::Array));
                    if values.len() > 256 || !self.budget.spend(1) {
                        return vec![TupleSlotValue::UnknownArray];
                    }
                }
                values
            }
            Type::Tuple(items) => {
                let inputs = items.iter().enumerate().map(|(index, ty)| {
                    let constraints = patterns
                        .iter()
                        .filter_map(|pattern| match &pattern.kind {
                            PatternKind::Tuple(items) => items.get(index),
                            _ => None,
                        })
                        .collect();
                    (ty, constraints)
                });
                self.product_values(inputs, depth, TupleSlotValue::Tuple)
            }
            Type::Record(fields) => {
                let inputs = fields.iter().map(|(name, ty)| {
                    let constraints = patterns
                        .iter()
                        .filter_map(|pattern| match &pattern.kind {
                            PatternKind::Record { fields } => fields
                                .iter()
                                .find(|(field, _)| field == name)
                                .map(|(_, pattern)| pattern),
                            _ => None,
                        })
                        .collect();
                    (ty, constraints)
                });
                self.product_values(inputs, depth, |values| {
                    TupleSlotValue::Record(
                        fields
                            .iter()
                            .zip(values)
                            // Optional fields may be absent, so their presence
                            // cannot prove coverage of the enclosing record.
                            .filter(|((_, ty), _)| !ty.is_option())
                            .map(|((name, _), value)| (name.clone(), value))
                            .collect(),
                    )
                })
            }
            Type::Union {
                name: owner,
                variants,
            } => {
                let values = variants
                    .iter()
                    .flat_map(|(name, fields)| {
                        self.constructor_values(owner, name, fields, patterns, depth)
                    })
                    .take(257)
                    .collect::<Vec<_>>();
                if values.len() > 256 {
                    vec![TupleSlotValue::Unknown]
                } else {
                    values
                }
            }
            _ => finite_values_for_type(&resolved, self.budget)
                .unwrap_or_else(|| vec![TupleSlotValue::Unknown]),
        }
    }

    fn product_is_covered<T>(&self, subject: &Type, arms: &[MatchArm<T>]) -> bool {
        let patterns = arms
            .iter()
            .filter(|arm| arm.guard.is_none())
            .map(|arm| &arm.pattern)
            .collect::<Vec<_>>();
        self.nested_values(subject, &patterns, 0)
            .iter()
            .all(|value| {
                patterns
                    .iter()
                    .any(|pattern| pattern_covers_value(pattern, value, self.budget))
            })
    }
}

// Prove top-level length coverage without expanding element products. This
// proof must not replace nested values: siblings may constrain which arm covers
// a given array value.
fn array_lengths_are_unconditionally_covered<T>(arms: &[MatchArm<T>]) -> bool {
    let unconditional = || {
        arms.iter()
            .filter(|arm| arm.guard.is_none())
            .filter_map(|arm| match &arm.pattern.kind {
                PatternKind::Array { elements, rest } if elements.iter().all(irrefutable) => {
                    Some((elements.len(), rest.is_some()))
                }
                _ => None,
            })
    };
    let Some(prefix) = unconditional()
        .filter_map(|(length, rest)| rest.then_some(length))
        .min()
    else {
        return false;
    };
    if prefix == 0 {
        return true;
    }
    let shorter = unconditional()
        .filter_map(|(length, _)| (length < prefix).then_some(length))
        .collect::<HashSet<_>>();
    shorter.len() == prefix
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
    let covered = covered_variant_names(
        type_name,
        arms,
        &variants,
        &Coverage {
            resolve_named: &Type::clone,
            field_names: &|_, _| None,
            budget,
        },
    );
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
        Type::Named(_) | Type::Applied { .. } => {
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
    if matches!(subject_ty, Type::Unknown) {
        diagnostics.push(
            Diagnostic::error(
                "non-exhaustive match on `unknown`: a fallback is required",
                span,
            )
            .with_label("the subject may contain values not covered by these patterns")
            .with_help("add an unguarded `_ ->` catch-all")
            .with_error_code(ErrorCode::NonExhaustiveMatch),
        );
    }
    let budget = CoverageBudget(Cell::new(16_384));
    let coverage = Coverage {
        resolve_named,
        field_names,
        budget: &budget,
    };
    if matches!(subject_ty, Type::Null | Type::TsUnion(_))
        && !subject_ty.is_string_literal_union()
        && !coverage.product_is_covered(subject_ty, arms)
    {
        diagnostics.push(
            Diagnostic::error(format!("non-exhaustive match on `{subject_ty}`"), span)
                .with_label("not all values covered")
                .with_help("add the missing cases, or a `_ ->` catch-all")
                .with_error_code(ErrorCode::NonExhaustiveMatch),
        );
    }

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

    if matches!(subject_ty, Type::Array(_))
        && !array_lengths_are_unconditionally_covered(arms)
        && !coverage.product_is_covered(subject_ty, arms)
    {
        diagnostics.push(
            Diagnostic::error(
                "non-exhaustive match on array: not all lengths and elements are covered",
                span,
            )
            .with_label("not all cases covered")
            .with_help("cover each shorter length and all elements of a rest pattern, or add a `_ ->` catch-all")
            .with_error_code(ErrorCode::NonExhaustiveMatch),
        );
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
    if matches!(subject_ty, Type::Tuple(_)) && !coverage.product_is_covered(subject_ty, arms) {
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

    if matches!(subject_ty, Type::Record(_))
        // Invalid constructor patterns already have a type error.
        && !arms.iter().any(|arm| matches!(arm.pattern.kind, PatternKind::Variant { .. }))
        && !coverage.product_is_covered(subject_ty, arms)
    {
        diagnostics.push(
            Diagnostic::error(
                "non-exhaustive match on record: not all field combinations are covered",
                span,
            )
            .with_label("not all cases covered")
            .with_help(
                "add match arms for the missing field combinations, or add a `_ ->` catch-all",
            )
            .with_error_code(ErrorCode::NonExhaustiveMatch),
        );
    }

    diagnostics
}

/// Returns the finite set of values for a type, or None if unbounded.
fn finite_values_for_type(ty: &Type, budget: &CoverageBudget) -> Option<Vec<TupleSlotValue>> {
    if !budget.spend(1) {
        return None;
    }

    match ty {
        Type::Null => Some(vec![TupleSlotValue::Null]),
        Type::StringLiteral(value) => Some(vec![TupleSlotValue::StringLiteral(value.clone())]),
        Type::NumberLiteral(value) => Some(vec![TupleSlotValue::NumberLiteral(value.clone())]),
        Type::BoolLiteral(value) => Some(vec![TupleSlotValue::Bool(*value)]),
        Type::Bool => Some(vec![
            TupleSlotValue::Bool(true),
            TupleSlotValue::Bool(false),
        ]),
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
        PatternKind::Literal(LiteralPattern::Null) => matches!(value, TupleSlotValue::Null),
        PatternKind::Literal(LiteralPattern::Bool(b)) => {
            matches!(value, TupleSlotValue::Bool(v) if v == b)
        }
        PatternKind::Literal(LiteralPattern::String(s)) => {
            matches!(value, TupleSlotValue::StringLiteral(v) if v == s)
        }
        PatternKind::Literal(LiteralPattern::Number(number)) => {
            matches!(value, TupleSlotValue::NumberLiteral(v) if *v == number.replace('_', ""))
        }
        PatternKind::Tuple(patterns) => {
            matches!(value, TupleSlotValue::Tuple(values) if patterns.len() == values.len()
                && patterns.iter().zip(values).all(|(p, v)| pattern_covers_value(p, v, budget)))
        }
        PatternKind::Array { elements, rest } => {
            if matches!(value, TupleSlotValue::UnknownArray) {
                return elements.is_empty() && rest.is_some();
            }
            matches!(value, TupleSlotValue::Array(values)
                if (elements.len() == values.len()
                    || (rest.is_some() && elements.len() <= values.len()))
                && elements.iter().zip(values).all(|(p, v)| pattern_covers_value(p, v, budget)))
        }
        PatternKind::Record { fields } => {
            matches!(value, TupleSlotValue::Record(values) if fields.iter().all(|(key, p)| {
                values.iter().find(|(name, _)| name == key)
                    .is_some_and(|(_, v)| pattern_covers_value(p, v, budget))
            }))
        }
        PatternKind::Variant { name, fields } => {
            let TupleSlotValue::Variant(value_name, values, names) = value else {
                return false;
            };
            if name.rsplit('.').next().unwrap_or(name) != value_name {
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
                    fields.iter().all(|(label, pattern)| {
                        names
                            .as_ref()
                            .and_then(|names| names.iter().position(|name| name == label))
                            .and_then(|index| values.get(index))
                            .is_some_and(|value| pattern_covers_value(pattern, value, budget))
                    })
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
    fn nested_named_variant_exhaustiveness_uses_declared_field_order() {
        for guard in ["", " when false"] {
            let diagnostics = check(&format!(
                "enum State {{ Enabled {{ count: number, on: boolean }}, Empty }}\n\
                 struct Row {{ state: State }}\n\
                 fn f(x: Row) {{ match x {{ \
                 {{ state: Enabled {{ on: true, count: n }} }} -> 1, \
                 {{ state: Enabled {{ count: n, on: false }} }}{guard} -> 0, \
                 {{ state: Empty }} -> 2 }} }}"
            ));
            if guard.is_empty() {
                assert!(!has_error_containing(&diagnostics, ""), "{diagnostics:?}");
            } else {
                assert!(
                    has_error(&diagnostics, ErrorCode::NonExhaustiveMatch),
                    "{diagnostics:?}"
                );
            }
        }
    }

    #[test]
    fn recursive_product_constraints_skip_nested_wildcards() {
        for arms in [
            "{ data: (true, _, _, _, _, _, _, _, _) } -> 1, { data: (false, _, _, _, _, _, _, _, _) } -> 0",
            "{ data: (true, _, _, _, _, _, _, _, _) } -> 1",
        ] {
            let diagnostics = check(&format!(
                "struct Row {{ data: (boolean, boolean, boolean, boolean, boolean, boolean, boolean, boolean, boolean) }}\n\
                 fn f(x: Row) {{ match x {{ {arms} }} }}"
            ));
            if arms.contains("false") {
                assert!(!has_error_containing(&diagnostics, ""), "{diagnostics:?}");
            } else {
                assert!(
                    has_error(&diagnostics, ErrorCode::NonExhaustiveMatch),
                    "{diagnostics:?}"
                );
            }
        }
        let diagnostics = check(
            "struct Inner { yes: boolean, ignored: (boolean, boolean, boolean, boolean, boolean, boolean, boolean, boolean) }\n\
             struct Row { data: (Inner, boolean) }\n\
             fn f(x: Option<Row>) { match x { \
             Some({ data: ({ yes: true }, _) }) -> 1, \
             Some({ data: ({ yes: false }, _) }) -> 0, None -> 2 } }",
        );
        assert!(!has_error_containing(&diagnostics, ""), "{diagnostics:?}");
    }

    #[test]
    fn standalone_record_exhaustiveness_checks_literals_and_guards() {
        let invalid = check(
            "struct Row { active: boolean }\nfn f(x: Row) { match x { { active: true } -> 1, None -> 0 } }",
        );
        assert!(has_error(&invalid, ErrorCode::TypeMismatch), "{invalid:?}");
        for tail in ["", ", { active: false } when false -> 0"] {
            let diagnostics = check(&format!(
                "struct Row {{ active: boolean }}\nfn f(x: Row) {{ match x {{ {{ active: true }} -> 1{tail} }} }}"
            ));
            assert!(
                has_error(&diagnostics, ErrorCode::NonExhaustiveMatch),
                "{diagnostics:?}"
            );
        }
        for arms in [
            "{ active: true } -> 1, { active: false } -> 0",
            "{ active } -> 1",
        ] {
            let diagnostics = check(&format!(
                "struct Row {{ active: boolean, ignored: number }}\nfn f(x: Row) {{ match x {{ {arms} }} }}"
            ));
            assert!(!has_error_containing(&diagnostics, ""), "{diagnostics:?}");
        }
    }

    #[test]
    fn nested_wildcards_only_cover_their_sibling_partition() {
        for guard in ["", " when false"] {
            let diagnostics = check(&format!(
                "fn f(x: (Option<boolean>, boolean)) {{ match x {{ \
                 (Some(_), true) -> 1, (Some(true), false) -> 2, \
                 (Some(false), false){guard} -> 3, (None, _) -> 0 }} }}"
            ));
            assert_eq!(
                has_error(&diagnostics, ErrorCode::NonExhaustiveMatch),
                !guard.is_empty(),
                "{diagnostics:?}"
            );
        }
    }

    #[test]
    fn constructor_exhaustiveness_skips_unrestricted_nested_products() {
        for tail in ["_", "(_, _, _, _, _, _, _, _)"] {
            let diagnostics = check(&format!(
                "enum Flag {{ Flag(boolean, (boolean, boolean, boolean, boolean, boolean, boolean, boolean, boolean)) }}\n\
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
                    "struct Row {{ n: number, data: (boolean, number) }}\n\
                     fn f(x: Option<{ty}>) {{ match x {{ Some({yes}) -> 1, Some({no}){guard} -> 2, None -> 0 }} }}"
                );
                let diagnostics = check(&source);
                if guard.is_empty() {
                    assert!(!has_error_containing(&diagnostics, ""), "{diagnostics:?}");
                } else {
                    assert!(
                        has_error(&diagnostics, ErrorCode::NonExhaustiveMatch),
                        "{source}: {diagnostics:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn unconstrained_large_tuple_positions_are_not_enumerated() {
        let diagnostics = check(
            "enum Flag { Flag(boolean, boolean, boolean, boolean, boolean, boolean, boolean, boolean) }\n\
             fn f(x: (boolean, Flag, Flag, Flag, Flag, Flag)) { match x { \
             (true, _, _, _, _, _) -> 1, (false, _, _, _, _, _) -> 0 } }",
        );
        assert!(!has_error_containing(&diagnostics, ""), "{diagnostics:?}");
    }

    #[test]
    fn coverage_budget_bounds_constrained_outer_product() {
        let diagnostics = check(
            "enum Flag { Flag(boolean, boolean, boolean, boolean, boolean, boolean, boolean, boolean) }\n\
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
            "enum Id { Id(number) }\nenum Status { Confirmed { id: Id }, Pending }\nfn f(x: Status) { match x { Confirmed { id: Id(n) } -> n, Pending -> 0 } }",
            "enum Flag { Enabled { on: boolean, n: number }, Empty }\nfn f(x: Flag) { match x { Empty -> 0, Enabled { n, on: true } -> n, Enabled { on: false, n } -> 0 } }",
            "fn f(x: Option<Array<number>>) { match x { Some([..xs]) -> 1, None -> 0 } }",
            "fn f(x: Option<(number, number)>) { match x { Some((a, b)) -> a, None -> 0 } }",
            "struct Pair { a: number, b: (number, number) }\nfn f(x: Option<Pair>) { match x { Some({ a, b: (b, c) }) -> a, None -> 0 } }",
        ] {
            let diagnostics = check(source);
            assert!(!has_error_containing(&diagnostics, ""), "{diagnostics:?}");
        }
        let diagnostics =
            check("fn f(x: Option<(number, number)>) { match x { Some((0, b)) -> b, None -> 0 } }");
        assert!(has_error(&diagnostics, ErrorCode::NonExhaustiveMatch));
        let diagnostics = check(
            "enum Flag { Enabled { on: boolean, n: number }, Empty }\nfn f(x: Flag) { match x { Empty -> 0, Enabled { n, on: true } -> n } }",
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
        let span = Span::new(0, 0, 1, 1);
        let mut pattern = Pattern {
            kind: PatternKind::Variant {
                name: "Leaf".to_owned(),
                fields: crate::parser::ast::VariantPatternFields::Positional(Vec::new()),
            },
            span,
        };
        for _ in 0..32 {
            pattern = Pattern {
                kind: PatternKind::Variant {
                    name: "Branch".to_owned(),
                    fields: crate::parser::ast::VariantPatternFields::Positional(vec![
                        pattern,
                        Pattern {
                            kind: PatternKind::Wildcard,
                            span,
                        },
                    ]),
                },
                span,
            };
        }
        let budget = CoverageBudget(Cell::new(1024));
        let values = Coverage {
            resolve_named: &|_| ty.clone(),
            field_names: &|_, _| None,
            budget: &budget,
        }
        .nested_values(&ty, &[&pattern], 0);
        assert!(!values.is_empty());
        assert!(budget.0.get() < 1024);
        let diagnostics = check(
            "enum Chain { Next(Chain), End }\n\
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
                "enum Tree {{ Branch(Tree, Tree), Leaf }}\n\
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
                "enum Tree {{ Branch(Tree, Tree), Leaf }}\n\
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
            "enum Inner { On(boolean), Off }\nfn f(x: Option<Inner>) { match x { Some(On(true)) -> 1, Some(On(false)) -> 2, Some(Off) -> 3, None -> 0 } }",
            "enum Flag { On(boolean), Off }\nfn f(x: (Flag, boolean)) { match x { (On(true), _) -> 1, (On(false), _) -> 2, (Off, _) -> 0 } }",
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
            "enum Inner { On(boolean), Off }\nfn f(x: Option<Inner>) { match x { Some(On(true)) -> 1, Some(Off) -> 3, None -> 0 } }",
            "enum Flag { On(boolean), Off }\nfn f(x: (Flag, boolean)) { match x { (On(true), _) -> 1, (Off, _) -> 0 } }",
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
enum Color { Red, Green, Blue }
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
enum Color { Red, Green, Blue }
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
