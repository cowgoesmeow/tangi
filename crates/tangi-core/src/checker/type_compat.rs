use std::sync::Arc;

use super::{Checker, Type};
use crate::interop::is_implicit_object_method;

/// Split a Foreign type name like `Foo<a, b<c>>` into a (base, args) pair
/// where args are the top-level comma-separated segments. Returns `None`
/// when the name carries no generic arguments.
fn split_foreign_name(foreign_name: &str) -> Option<(&str, Vec<&str>)> {
    let open = foreign_name.find('<')?;
    let base = &foreign_name[..open];
    let inner = foreign_name.get(open + 1..foreign_name.len() - 1)?;
    let mut depth = 0;
    let mut start = 0;
    let mut args: Vec<&str> = Vec::new();
    for (i, c) in inner.char_indices() {
        match c {
            '<' => depth += 1,
            '>' => depth -= 1,
            ',' if depth == 0 => {
                args.push(inner[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
    }
    args.push(inner[start..].trim());
    Some((base, args))
}

/// Strip generic arguments from a Foreign type name for base-name
/// comparisons. `Context<unknown>` → `Context`, `Router<A, B>` →
/// `Router`, `Foo` → `Foo`.
pub(crate) fn foreign_base(name: &str) -> &str {
    name.split('<').next().unwrap_or(name)
}

/// True if two Foreign names share a base (e.g. `TypedResponse<_, 201, _>`
/// and `TypedResponse<_, 400, _>` both have base `TypedResponse`). Used
/// by match-arm unification to decide when two different narrow
/// instantiations should form a `TsUnion` rather than emit an
/// incompatible-arm error.
pub(crate) fn same_foreign_base(a: &str, b: &str) -> bool {
    let a_base = foreign_base(a);
    !a_base.is_empty() && a_base == foreign_base(b)
}

/// True if a Foreign type name like `Router<E>` contains an arg that looks
/// like an unresolved type parameter (single uppercase letter). Used to stay
/// permissive for same-base-name Foreigns when the checker hasn't yet
/// substituted a type parameter through the call chain.
fn has_type_param_arg(foreign_name: &str) -> bool {
    let Some((_, args)) = split_foreign_name(foreign_name) else {
        return false;
    };
    args.iter()
        .any(|a| a.len() == 1 && a.chars().next().is_some_and(|c| c.is_ascii_uppercase()))
}

impl Checker {
    /// Pad a Foreign type name with .d.ts-declared default type parameters.
    /// Returns `None` when no padding applied (either the name isn't in the
    /// registry, its arg count already matches the declaration, or there
    /// are no trailing defaults to supply). Callers should fall back to
    /// the original string when `None` is returned.
    fn normalize_foreign_name(&self, name: &str) -> Option<String> {
        let (base, args) = split_foreign_name(name)?;
        let param_infos = self.dts_generic_params.get(base)?;
        if args.len() >= param_infos.len() {
            return None;
        }
        let mut padded: Vec<String> = args.iter().map(|s| (*s).to_string()).collect();
        for info in &param_infos[args.len()..] {
            let Some(default_ts) = &info.default else {
                break;
            };
            padded.push(crate::interop::wrap_boundary_type(default_ts).to_string());
        }
        if padded.len() == args.len() {
            return None;
        }
        Some(format!("{}<{}>", base, padded.join(", ")))
    }

    /// Unfold a `Type::Named` that resolves to a `TypeDef::Alias` (structural
    /// alias). Nominal defs (record / union / newtype / opaque) and names that
    /// don't refer to a user-declared type return `None`.
    pub(crate) fn unfold_structural_alias(&self, ty: &Type) -> Option<Type> {
        let (Type::Named(name) | Type::Applied { name, .. }) = ty else {
            return None;
        };
        let info = self.env.lookup_type(name)?;
        if (info.opaque || info.attrs.brand)
            && !crate::record_resolution::is_scoped_alias(&info.def)
        {
            return None;
        }
        if crate::record_resolution::is_scoped_alias(&info.def) {
            let mut current = ty.clone();
            let mut active = Vec::new();
            loop {
                if active.contains(&current) || active.len() >= 64 {
                    return None;
                }
                let (Type::Named(name) | Type::Applied { name, .. }) = &current else {
                    return Some(current);
                };
                let Some(info) = self.env.lookup_type(name) else {
                    return Some(current);
                };
                if !crate::record_resolution::is_scoped_alias(&info.def) {
                    return Some(current);
                }
                let crate::parser::ast::TypeDef::Alias(alias) = &info.def else {
                    return Some(current);
                };
                let target = self.env.resolve_type_expression(alias);
                let target = match &current {
                    Type::Applied { args, .. } => {
                        super::type_var::substitute_params(&target, &info.type_params, args)
                    }
                    _ => target,
                };
                active.push(current);
                current = target;
            }
        }
        if !matches!(
            info.def,
            crate::parser::ast::TypeDef::Alias(_)
                | crate::parser::ast::TypeDef::StringLiteralUnion(_)
        ) {
            return None;
        }
        let resolved = self.env.resolve_to_concrete(ty);
        (resolved != *ty).then_some(resolved)
    }

    /// Project a nominal type to its concrete definition for structural consumers.
    /// Applied struct arguments are substituted while projecting their fields.
    pub(crate) fn resolve_named_to_concrete(&self, ty: &Type) -> Option<Type> {
        if let Some(input) = self.input_concrete(ty) {
            return Some(input);
        }
        if let Some(surface) = self.class_surface(ty) {
            return Some(surface);
        }
        if let Type::Named(name) | Type::Applied { name, .. } = ty {
            if self.env.lookup_type(name).is_some_and(|info| info.opaque)
                && !self.local_type_names.contains(name)
            {
                return None;
            }
            let resolved = self.env.resolve_to_concrete(ty);
            if &resolved != ty {
                Some(resolved)
            } else {
                self.env.lookup(name).cloned()
            }
        } else {
            None
        }
    }

    /// Like `types_compatible` but treats `unknown` as a wildcard on BOTH sides.
    /// Used for match arm unification where `Result<unknown, E>` should unify
    /// with `Result<T, unknown>`.
    pub(crate) fn types_unifiable(&self, a: &Type, b: &Type) -> bool {
        if a.is_undetermined() || b.is_undetermined() {
            return true;
        }
        match (a, b) {
            (Type::Never | Type::Null, _)
            | (_, Type::Never | Type::Null)
            | (Type::NumberLiteral(_), Type::NumberLiteral(_) | Type::Number)
            | (Type::Number, Type::NumberLiteral(_))
            | (Type::BoolLiteral(_), Type::BoolLiteral(_) | Type::Bool)
            | (Type::Bool, Type::BoolLiteral(_))
            | (Type::StringLiteral(_), Type::StringLiteral(_) | Type::String)
            | (Type::String, Type::StringLiteral(_)) => true,
            (a, b) if a.is_string_literal_union() && b.is_string_literal_union() => true,
            (a, b) if a.is_result() && b.is_result() => {
                match (a.result_ok(), a.result_err(), b.result_ok(), b.result_err()) {
                    (Some(o1), Some(e1), Some(o2), Some(e2)) => {
                        self.types_unifiable(o1, o2) && self.types_unifiable(e1, e2)
                    }
                    _ => true,
                }
            }
            (a, b) if a.is_option() && b.is_option() => {
                match (a.option_inner(), b.option_inner()) {
                    (Some(ai), Some(bi)) => self.types_unifiable(ai, bi),
                    _ => true,
                }
            }
            (Type::Promise(a), Type::Promise(b)) => {
                self.types_unifiable(a, b)
                    || self.types_unifiable(&a.awaited_type(), &b.awaited_type())
            }
            (Type::Array(a), Type::Array(b)) => self.types_unifiable(a, b),
            (Type::Applied { name: a, args: xs }, Type::Applied { name: b, args: ys }) => {
                a == b
                    && xs.len() == ys.len()
                    && xs
                        .iter()
                        .zip(ys.iter())
                        .all(|(x, y)| self.types_unifiable(x, y))
            }
            (Type::Record(xs), Type::Record(ys)) if xs.len() == ys.len() => {
                xs.iter().all(|(key, x)| {
                    ys.iter()
                        .any(|(name, y)| key == name && self.types_unifiable(x, y))
                })
            }
            (Type::Tuple(a), Type::Tuple(b)) => {
                a.len() == b.len()
                    && a.iter()
                        .zip(b.iter())
                        .all(|(x, y)| self.types_unifiable(x, y))
            }
            // Same-base Foreigns with different instantiations (e.g. hono's
            // `TypedResponse<_, 201, "json">` vs `TypedResponse<_, 400, "json">`
            // across match arms) unify into a TsUnion in `merge_types` —
            // callers treat them as unifiable so the match arm check doesn't
            // reject before the union can be formed.
            (Type::Foreign { name: a_name, .. }, Type::Foreign { name: b_name, .. })
                if same_foreign_base(a_name, b_name) =>
            {
                true
            }
            (Type::TsUnion(parts), other) | (other, Type::TsUnion(parts)) => {
                parts.iter().any(|p| self.types_unifiable(p, other))
            }
            _ => self.types_compatible(a, b),
        }
    }

    /// Merge two types by filling `unknown` holes from the other side.
    /// `Result<unknown, AuthError>` + `Result<Option<Session>, unknown>` →
    /// `Result<Option<Session>, AuthError>`
    pub(crate) fn merge_types(a: &Type, b: &Type) -> Type {
        Self::merge_evidence::<true>(a, b)
    }

    // In a value join only Never denotes an uninhabited slot. Inference
    // also uses Unknown as a hole until all constraints have arrived.
    pub(super) fn merge_evidence<const INFERENCE: bool>(a: &Type, b: &Type) -> Type {
        match (a, b) {
            (Type::Unknown, _) | (_, Type::Unknown) if !INFERENCE => Type::Unknown,
            (Type::Unknown | Type::Error, _) => b.clone(),
            (_, Type::Unknown | Type::Error) => a.clone(),
            (Type::Never, _) => b.clone(),
            (_, Type::Never) => a.clone(),
            (Type::Null, Type::Null) => Type::Null,
            (Type::Null, other) | (other, Type::Null) if !matches!(other, Type::TsUnion(_)) => {
                Type::TsUnion(vec![a.clone(), b.clone()])
            }
            (Type::Number, Type::NumberLiteral(_)) | (Type::NumberLiteral(_), Type::Number) => {
                Type::Number
            }
            (Type::Bool, Type::BoolLiteral(_)) | (Type::BoolLiteral(_), Type::Bool) => Type::Bool,
            (Type::BoolLiteral(x), Type::BoolLiteral(y)) if x != y => Type::Bool,
            (Type::NumberLiteral(x), Type::NumberLiteral(y)) if x != y => {
                Type::TsUnion(vec![a.clone(), b.clone()])
            }
            (Type::String, Type::StringLiteral(_)) | (Type::StringLiteral(_), Type::String) => {
                Type::String
            }
            (Type::StringLiteral(a), Type::StringLiteral(b)) if a != b => Type::TsUnion(vec![
                Type::StringLiteral(a.clone()),
                Type::StringLiteral(b.clone()),
            ]),
            (Type::Foreign { name: a_name, .. }, Type::Foreign { name: b_name, .. })
                if a_name != b_name && same_foreign_base(a_name, b_name) =>
            {
                Type::TsUnion(vec![a.clone(), b.clone()])
            }
            (Type::String, union) | (union, Type::String) if union.is_string_literal_union() => {
                Type::String
            }
            (Type::TsUnion(left), Type::TsUnion(right)) => Self::merge_union_members(left, right),
            (Type::TsUnion(parts), other) => {
                let mut merged = parts.clone();
                if !merged.iter().any(|p| p == other) {
                    merged.push(other.clone());
                }
                Type::TsUnion(merged)
            }
            (other, Type::TsUnion(parts)) => {
                Self::merge_union_members(std::slice::from_ref(other), parts)
            }
            (a, b) if a.is_result() && b.is_result() => {
                let ok = Self::merge_evidence::<INFERENCE>(
                    a.result_ok().unwrap_or(&Type::Unknown),
                    b.result_ok().unwrap_or(&Type::Unknown),
                );
                let err = Self::merge_evidence::<INFERENCE>(
                    a.result_err().unwrap_or(&Type::Unknown),
                    b.result_err().unwrap_or(&Type::Unknown),
                );
                Type::result_of(ok, err)
            }
            (a, b) if a.is_option() && b.is_option() => {
                let a_inner = a.option_inner().cloned().unwrap_or(Type::Unknown);
                let b_inner = b.option_inner().cloned().unwrap_or(Type::Unknown);
                Type::option_of(Self::merge_evidence::<INFERENCE>(&a_inner, &b_inner))
            }
            (Type::Promise(a_inner), Type::Promise(b_inner)) => Type::Promise(Arc::new(
                Self::merge_evidence::<INFERENCE>(a_inner, b_inner),
            )),
            (Type::Array(a_inner), Type::Array(b_inner)) => Type::Array(Arc::new(
                Self::merge_evidence::<INFERENCE>(a_inner, b_inner),
            )),
            (Type::Applied { name: a, args: xs }, Type::Applied { name: b, args: ys })
                if a == b && xs.len() == ys.len() =>
            {
                Type::Applied {
                    name: a.clone(),
                    args: xs
                        .iter()
                        .zip(ys.iter())
                        .map(|(x, y)| Self::merge_evidence::<INFERENCE>(x, y))
                        .collect(),
                }
            }
            (Type::Record(left), Type::Record(right)) if left.len() == right.len() => {
                let fields = left
                    .iter()
                    .map(|(key, x)| {
                        let (_, y) = right.iter().find(|(name, _)| name == key)?;
                        Some((key.clone(), Self::merge_evidence::<INFERENCE>(x, y)))
                    })
                    .collect::<Option<Vec<_>>>();
                fields.map(Type::Record).unwrap_or_else(|| a.clone())
            }
            (Type::Tuple(a_elems), Type::Tuple(b_elems)) if a_elems.len() == b_elems.len() => {
                Type::Tuple(
                    a_elems
                        .iter()
                        .zip(b_elems.iter())
                        .map(|(x, y)| Self::merge_evidence::<INFERENCE>(x, y))
                        .collect(),
                )
            }
            _ => a.clone(),
        }
    }

    fn merge_union_members(left: &[Type], right: &[Type]) -> Type {
        let mut merged = left.to_vec();
        for member in right {
            if !merged.contains(member) {
                merged.push(member.clone());
            }
        }
        Type::TsUnion(merged)
    }

    /// Check if an actual record is compatible with an expected record.
    /// Fields with Settable or Option types can be omitted (default to Unchanged/None).
    fn records_compatible(
        &self,
        expected: &[(String, Type)],
        actual: &[(String, Type)],
        unknown_is_absence: bool,
    ) -> bool {
        // Empty expected record (from unresolved generics in npm types) accepts any record
        if expected.is_empty() && !actual.is_empty() {
            return true;
        }
        // Every expected field must either match an actual field or be omittable
        expected.iter().all(|(name, ty)| {
            if let Some((_, act_ty)) = actual.iter().find(|(n, _)| n == name) {
                if self.types_compatible_inner(ty, act_ty, unknown_is_absence) {
                    true
                } else if let Type::Settable(inner) = ty {
                    // Settable<T> accepts T directly (user provides value, not Settable wrapper)
                    self.types_compatible_inner(inner, act_ty, unknown_is_absence)
                } else {
                    false
                }
            } else {
                // Field omitted — OK if it's Settable, Option, or one of the implicit
                // Object.prototype methods that the interop boundary injects on every
                // Record. Every JS object inherits these, so a Tangi value lacking them
                // explicitly is still assignable to a parameter shape that does.
                ty.mutation_payload().is_some() || ty.is_settable() || ty.is_option() || is_implicit_object_method(name)
            }
        })
        // No extra fields in actual that aren't in expected — implicit Object methods
        // on the actual side don't count as "extra" for the same reason.
        && actual.iter().all(|(name, _)| {
            expected.iter().any(|(n, _)| n == name) || is_implicit_object_method(name)
        })
    }

    /// Preserve native boundary contracts that lose distinctions during
    /// projection: nullable record fields and nominal tagged payloads.
    pub(super) fn native_argument_compatible(
        &self,
        expected: &Type,
        actual: &Type,
        argument: Option<&crate::parser::ast::Expr>,
        native_verified: bool,
    ) -> bool {
        // Native contextual function assignability is checked before projection.
        // Foreign generic inputs may retain any/unknown in a declaration while
        // the supplied callback has a concrete instantiation.
        if native_verified
            && matches!(
                (expected, actual),
                (Type::Function { .. }, Type::Function { .. })
            )
        {
            return true;
        }
        // A selected foreign signature can accept a fixed tuple as an array.
        // Native tuples alone do not grant a length-changing array permission.
        if native_verified && let (Type::Array(element), Type::Tuple(items)) = (expected, actual) {
            return items
                .iter()
                .all(|item| self.types_compatible(element, item));
        }
        if let Some(payload) = expected.option_inner()
            && !actual.is_option()
            && self.types_compatible(payload, actual)
        {
            return true;
        }
        if self.required_undefined_payload_compatible(expected, actual, true) {
            return true;
        }
        // Optional nullable foreign parameters add a third state without
        // invalidating callers that already supply Option<T> or a bare T.
        // This is boundary-only: ordinary Settable values still require Value.
        if let Type::Settable(inner) = expected {
            if actual.is_settable() {
                return self.types_compatible(expected, actual);
            }
            return if actual.is_option() {
                self.types_compatible(
                    &Type::option_of(Type::TsUnion(vec![(**inner).clone(), Type::Null])),
                    actual,
                )
            } else {
                self.types_compatible(inner, actual)
            };
        }
        let concrete = self.resolve_named_to_concrete(actual);
        // A required TS T | null | undefined key accepts every explicit
        // Settable state. Keep this directional and boundary-only.
        if let Type::Settable(inner) = concrete.as_ref().unwrap_or(actual)
            && let Some(payload) = expected.option_inner()
        {
            return self.types_compatible(payload, &Type::Null)
                && self.types_compatible(payload, inner);
        }
        if native_verified && let Some(resolved @ Type::Foreign { .. }) = &concrete {
            return self.types_compatible(expected, resolved);
        }
        if let Type::TsUnion(arms) = expected {
            // TSRS checked each payload against its own arm. Keep that correlation:
            // a single arm need not accept every variant of the source enum.
            return native_verified
                && self.native_tagged_argument_compatible(actual, argument, |variant| {
                    arms.iter().any(|arm| {
                        matches!(arm, Type::Record(fields) if self.accepts_variant(fields, variant))
                    })
                });
        }
        let Type::Record(fields) = expected else {
            return false;
        };
        if let Type::Record(actual_fields) = concrete.as_ref().unwrap_or(actual) {
            return fields.iter().all(|(name, expected)| {
                actual_fields
                    .iter()
                    .find(|(actual, _)| actual == name)
                    .map_or_else(
                        || {
                            expected.is_option()
                                || expected.is_settable()
                                || is_implicit_object_method(name)
                        },
                        |(_, actual)| {
                            self.types_compatible(expected, actual)
                                || self.native_argument_compatible(
                                    expected,
                                    actual,
                                    None,
                                    native_verified,
                                )
                        },
                    )
            }) && (native_verified
                || argument.is_some_and(|arg| {
                    matches!(arg.kind, crate::parser::ast::ExprKind::Identifier(_))
                })
                || actual_fields.iter().all(|(name, _)| {
                    fields.iter().any(|(expected, _)| expected == name)
                        || is_implicit_object_method(name)
                }));
        }
        self.native_tagged_argument_compatible(actual, argument, |variant| {
            self.accepts_variant(fields, variant)
        })
    }

    fn accepts_variant(&self, fields: &[(String, Type)], variant: &str) -> bool {
        fields.iter().any(|(name, tag)| {
            name == crate::type_layout::TAG_FIELD
                && self.types_compatible(tag, &Type::StringLiteral(variant.to_owned()))
        })
    }

    fn native_tagged_argument_compatible(
        &self,
        actual: &Type,
        argument: Option<&crate::parser::ast::Expr>,
        accepts: impl Fn(&str) -> bool,
    ) -> bool {
        let (Type::Named(name) | Type::Applied { name, .. } | Type::Union { name, .. }) = actual
        else {
            return false;
        };
        let Some(info) = self.env.lookup_type(name) else {
            return false;
        };
        let crate::parser::ast::TypeDef::Union(variants) = &info.def else {
            return false;
        };
        if let Some(crate::parser::ast::Expr {
            kind:
                crate::parser::ast::ExprKind::Construct {
                    type_name,
                    args,
                    spread: None,
                    ..
                },
            ..
        }) = argument
            && args.is_empty()
            && variants
                .iter()
                .any(|variant| variant.name == *type_name && variant.fields.is_empty())
        {
            return accepts(type_name);
        }
        !variants.is_empty() && variants.iter().all(|variant| accepts(&variant.name))
    }

    pub(crate) fn types_compatible(&self, expected: &Type, actual: &Type) -> bool {
        self.types_compatible_inner(expected, actual, true)
    }

    /// Record inputs must prove that unknown payloads fit the final solution.
    /// Literal absence is represented separately by the record input checker.
    pub(super) fn record_types_compatible(&self, expected: &Type, actual: &Type) -> bool {
        self.types_compatible_inner(expected, actual, false)
    }

    fn required_undefined_payload_compatible(
        &self,
        expected: &Type,
        actual: &Type,
        unknown_is_absence: bool,
    ) -> bool {
        let Type::TsUnion(parts) = expected else {
            return false;
        };
        let Some(payload) = actual.option_inner() else {
            return false;
        };
        parts.contains(&Type::Undefined)
            && ((unknown_is_absence && matches!(payload, Type::Unknown | Type::Never))
                || self.types_compatible_inner(expected, payload, unknown_is_absence))
    }

    /// Find the first failing structural member without erasing nominal boundaries.
    pub(super) fn structural_mismatch_path(
        &self,
        expected: &Type,
        actual: &Type,
    ) -> Option<String> {
        fn descend(
            checker: &Checker,
            expected: &Type,
            actual: &Type,
            depth: usize,
        ) -> Option<String> {
            if depth == 64 || checker.types_compatible(expected, actual) {
                return None;
            }
            let expected_alias = checker.unfold_structural_alias(expected);
            let actual_alias = checker.unfold_structural_alias(actual);
            let expected = expected_alias.as_ref().unwrap_or(expected);
            let actual = actual_alias.as_ref().unwrap_or(actual);
            if let (Type::Array(expected), Type::Array(actual)) = (expected, actual) {
                return Some(format!(
                    "[]{}",
                    descend(checker, expected, actual, depth + 1)
                        .map(|path| format!(".{path}"))
                        .unwrap_or_default()
                ));
            }
            let (Type::Record(fields), Type::Record(source)) = (expected, actual) else {
                return None;
            };
            for (name, ty) in fields {
                match source.iter().find(|(key, _)| key == name) {
                    Some((_, found)) if !checker.types_compatible(ty, found) => {
                        return Some(match descend(checker, ty, found, depth + 1) {
                            Some(path) => format!("{name}.{path}"),
                            None => name.clone(),
                        });
                    }
                    None if ty.mutation_payload().is_none()
                        && !ty.is_option()
                        && !ty.is_settable()
                        && !is_implicit_object_method(name) =>
                    {
                        return Some(name.clone());
                    }
                    _ => {}
                }
            }
            source
                .iter()
                .find(|(name, _)| {
                    !fields.iter().any(|(key, _)| key == name) && !is_implicit_object_method(name)
                })
                .map(|(name, _)| name.clone())
        }
        descend(self, expected, actual, 0)
    }

    #[allow(clippy::too_many_lines)]
    #[allow(clippy::cognitive_complexity)]
    fn types_compatible_inner(
        &self,
        expected: &Type,
        actual: &Type,
        unknown_is_absence: bool,
    ) -> bool {
        if let Some(signatures) = expected.overload_signatures() {
            return signatures.iter().all(|signature| {
                self.types_compatible_inner(signature, actual, unknown_is_absence)
            });
        }
        if let Some(signatures) = actual.overload_signatures() {
            return signatures.iter().any(|signature| {
                self.types_compatible_inner(expected, signature, unknown_is_absence)
            });
        }
        if let Some(payload) = expected.mutation_payload() {
            return self.types_compatible_inner(
                payload,
                actual.mutation_payload().unwrap_or(actual),
                unknown_is_absence,
            );
        }
        if let Some(payload) = actual.mutation_payload() {
            return expected.option_inner().is_some_and(|inner| {
                self.types_compatible_inner(
                    inner,
                    payload.option_inner().unwrap_or(payload),
                    unknown_is_absence,
                )
            });
        }
        if let Some(inner) = expected.readonly_field_inner() {
            return self.types_compatible_inner(
                inner,
                actual.readonly_field_inner().unwrap_or(actual),
                unknown_is_absence,
            );
        }
        if let Some(inner) = actual.readonly_field_inner() {
            return self.types_compatible_inner(expected, inner, unknown_is_absence);
        }
        // Compare readonly permissions on each union alternative, not on the
        // union container (which has no write permission of its own).
        if expected.readonly_inner().is_some()
            && let Type::TsUnion(members) = actual
        {
            return members
                .iter()
                .all(|member| self.types_compatible_inner(expected, member, unknown_is_absence));
        }
        if actual.readonly_inner().is_some()
            && let Type::TsUnion(members) = expected
        {
            return members
                .iter()
                .any(|member| self.types_compatible_inner(member, actual, unknown_is_absence));
        }
        if let Some(inner) = expected.readonly_inner() {
            let actual = actual.without_readonly();
            match (inner, actual) {
                (Type::Array(element), Type::Tuple(items)) => {
                    return items.iter().all(|item| {
                        self.types_compatible_inner(
                            element,
                            item.without_readonly(),
                            unknown_is_absence,
                        )
                    });
                }
                (Type::Array(element), Type::Array(item)) => {
                    return self.types_compatible_inner(
                        element,
                        item.without_readonly(),
                        unknown_is_absence,
                    );
                }
                (Type::Tuple(expected), Type::Tuple(actual)) => {
                    return expected.len() == actual.len()
                        && expected.iter().zip(actual).all(|(expected, actual)| {
                            self.types_compatible_inner(
                                expected,
                                actual.without_readonly(),
                                unknown_is_absence,
                            )
                        });
                }
                _ => {}
            }
            return self.types_compatible_inner(inner, actual, unknown_is_absence);
        }
        if actual.readonly_inner().is_some()
            && !matches!(expected, Type::Unknown | Type::Error | Type::Var(_))
        {
            return false;
        }
        if !unknown_is_absence {
            use super::type_var::{self, TypeVar};
            if let Type::Var(var) = expected
                && let TypeVar::Link { type_ } = type_var::snapshot(var)
            {
                return self.types_compatible_inner(&type_, actual, false);
            }
            if let Type::Var(var) = actual
                && let TypeVar::Link { type_ } = type_var::snapshot(var)
            {
                return self.types_compatible_inner(expected, &type_, false);
            }
            // During generic evidence comparison, an absent slot on either
            // side contributes no constraint. Assignments are directional below.
            if matches!(expected, Type::Unknown | Type::Error | Type::Never)
                || matches!(actual, Type::Error | Type::Never)
            {
                return true;
            }
            if let Type::TsUnion(members) = actual {
                return members
                    .iter()
                    .all(|member| self.types_compatible_inner(expected, member, false));
            }
            if let Type::TsUnion(members) = expected {
                return members
                    .iter()
                    .any(|member| self.types_compatible_inner(member, actual, false));
            }
            let generic_id = |ty: &Type| match ty {
                Type::Var(var) => match type_var::snapshot(var) {
                    TypeVar::Generic { id } => Some(id),
                    TypeVar::Unbound { .. } | TypeVar::Link { .. } => None,
                },
                _ => None,
            };
            let expected_generic = generic_id(expected);
            let actual_generic = generic_id(actual);
            if expected_generic.is_some() || actual_generic.is_some() {
                if let Some(unfolded) = self.unfold_structural_alias(expected) {
                    return self.types_compatible_inner(&unfolded, actual, false);
                }
                if let Some(unfolded) = self.unfold_structural_alias(actual) {
                    return self.types_compatible_inner(expected, &unfolded, false);
                }
                // Caller generics denote fixed, arbitrary types. An inferred
                // aggregate or a different caller parameter cannot replace one.
                return expected_generic.is_some() && expected_generic == actual_generic;
            }
            // A rigid caller generic is not evidence that an unknown input
            // has that type. Keep unknown widening only for an unknown target.
            if matches!(actual, Type::Unknown) && !matches!(expected, Type::Unknown | Type::Error) {
                return false;
            }
        }
        // Error in either position: suppress cascading errors by accepting any type
        if matches!(expected, Type::Error) || matches!(actual, Type::Error) {
            return true;
        }
        // Unknown/Var as EXPECTED: anything can be assigned to unknown (widening)
        if matches!(expected, Type::Unknown | Type::Var(_)) {
            return true;
        }
        // Var as ACTUAL: type variables are still being inferred, allow them
        if matches!(actual, Type::Var(_)) {
            return true;
        }
        // Unknown as actual with concrete expected: not compatible (same as TypeScript's unknown)
        if matches!(actual, Type::Unknown) {
            return false;
        }

        // A non-returning expression fits every target. The converse would
        // permit writing an inhabited payload into an impossible variant.
        if matches!(actual, Type::Never) || matches!(expected, Type::Never) {
            return matches!(actual, Type::Never);
        }

        if let Some(fields) = self.input_fields(expected) {
            if let Some(source) = self.input_fields(actual) {
                return fields.iter().all(|(name, ty, optional)| {
                    source.iter().find(|(key, _, _)| key == name).map_or(
                        *optional,
                        |(_, actual, source_optional)| {
                            (*optional || !source_optional)
                                && self.types_compatible_inner(ty, actual, unknown_is_absence)
                        },
                    )
                });
            }
            let concrete = self.resolve_named_to_concrete(actual);
            let Type::Record(source) = concrete.as_ref().unwrap_or(actual) else {
                return false;
            };
            return fields.iter().all(|(name, ty, optional)| {
                source
                    .iter()
                    .find(|(key, _)| key == name)
                    .map_or(*optional, |(_, actual)| {
                        self.types_compatible_inner(ty, actual, unknown_is_absence)
                    })
            });
        }
        if let Type::Named(owner) | Type::Applied { name: owner, .. } = expected
            && self.class_private_storage(expected, None)
            && !self.class_descends_from(actual, owner)
        {
            return false;
        }
        if let Type::Named(owner) = expected
            && self.class_descends_from(actual, owner)
        {
            return true;
        }
        // Structural alias unfolding: `type F = () -> string` names a
        // structural shape, so `Named("F")` must unfold to its RHS before
        // comparison. Nominal types (record defs, tagged unions, newtypes,
        // opaque) stay nominal — only `TypeDef::Alias` unfolds.
        if let Some(unfolded) = self.unfold_structural_alias(expected) {
            return self.types_compatible_inner(&unfolded, actual, unknown_is_absence);
        }
        if let Some(unfolded) = self.unfold_structural_alias(actual) {
            return self.types_compatible_inner(expected, &unfolded, unknown_is_absence);
        }

        if self.required_undefined_payload_compatible(expected, actual, unknown_is_absence) {
            return true;
        }

        // Result<T, E> is never compatible with a non-Result expected type.
        // Users must unwrap with `?` or handle with `match`.
        if actual.is_result() && !expected.is_result() {
            return false;
        }

        // Option<T> is never compatible with a non-Option expected type.
        // Users must unwrap with `match` or pattern binding. TsUnion
        // delegates to the per-member recursion further down.
        if actual.is_option() && !expected.is_option() && !matches!(expected, Type::TsUnion(_)) {
            return false;
        }

        if matches!(actual, Type::Foreign { .. })
            && let Type::Named(name) | Type::Applied { name, .. } = expected
            && self
                .env
                .lookup_type(name)
                .is_some_and(|info| info.attrs.brand)
        {
            return false;
        }
        // Foreign types: reject primitives, permissive otherwise.
        // Foreign-vs-Foreign is permissive because npm types often have subtype
        // relationships (e.g. SQLiteColumn extends SQLWrapper) that Tangi can't verify —
        // EXCEPT when both sides share a base name with fully-resolved (non
        // type-parameter) generic args: `Router<A>` and `Router<B>` are the
        // same class with different instantiations and must not be freely
        // interchangeable. If either side still contains an unresolved
        // type-parameter placeholder (single uppercase letter like `E`, `T`,
        // a leftover from a pipe/generic-inference gap), fall back to
        // permissive because we can't yet decide equivalence. Bare-vs-encoded
        // (e.g. `Context` vs `Context<{ Bindings: Bindings }>`) is the same
        // situation one step earlier: bare Foreigns only arise when the
        // resolver stripped args containing an active type parameter, so the
        // real question is whether `Bindings` would unify with that stripped
        // param — which can't be answered at compat time from a name string.
        if let (Type::Foreign { name: e_name, .. }, Type::Foreign { name: a_name, .. }) =
            (expected, actual)
        {
            // Normalize both sides against the .d.ts default-type-parameter
            // registry so a user's 1-arg `Foo<A>` can match a library's
            // 3-arg `Foo<A, any, {}>` when the declaration supplies the
            // missing defaults.
            let e_normalized = self.normalize_foreign_name(e_name);
            let a_normalized = self.normalize_foreign_name(a_name);
            let e_ref = e_normalized.as_deref().unwrap_or(e_name);
            let a_ref = a_normalized.as_deref().unwrap_or(a_name);
            let e_base = e_ref.split('<').next().unwrap_or(e_ref);
            let a_base = a_ref.split('<').next().unwrap_or(a_ref);
            if e_base == a_base {
                let e_has_args = e_ref.contains('<');
                let a_has_args = a_ref.contains('<');
                if e_has_args != a_has_args {
                    return true;
                }
                if !has_type_param_arg(e_ref) && !has_type_param_arg(a_ref) {
                    return e_ref == a_ref;
                }
            }
            return true;
        }
        if let Type::Foreign { .. } = expected {
            return !actual.is_primitive();
        }
        if let Type::Foreign { .. } = actual {
            return !expected.is_primitive();
        }

        // Brands are nominal at their input boundary, even in their defining
        // module. Only ordinary brands may widen to their representation.
        if let Type::Named(name) | Type::Applied { name, .. } = actual
            && let Some(info) = self.env.lookup_type(name)
            && info.attrs.brand
            && (!info.opaque || self.local_type_names.contains(name))
            && let crate::parser::ast::TypeDef::Alias(alias) = &info.def
        {
            if expected == actual {
                return true;
            }
            if let Type::Named(target) | Type::Applied { name: target, .. } = expected
                && self
                    .env
                    .lookup_type(target)
                    .is_some_and(|target| target.attrs.brand)
            {
                return false;
            }
            let mut representation = self.env.resolve_type_expression(alias);
            if let Type::Applied { args, .. } = actual {
                representation =
                    super::type_var::substitute_params(&representation, &info.type_params, args);
            }
            return self.types_compatible_inner(expected, &representation, unknown_is_absence);
        }

        // Nominal: a Tangi Named type is only compatible with the same Named type.
        // Structural matching only applies when the *expected* side is an anonymous
        // Record (inline type annotation or foreign .d.ts object type) — a Tangi Named
        // type can satisfy it by shape.
        let actual_concrete = self.resolve_named_to_concrete(actual);

        if let Some(Type::Record(ref act_fields)) = actual_concrete
            && let Type::Record(exp_fields) = expected
        {
            return self.records_compatible(exp_fields, act_fields, unknown_is_absence);
        }

        // TsUnion as actual: every member must be compatible with expected.
        // Pulled out as an early exit so the match below doesn't need to repeat this in every arm.
        if let Type::TsUnion(members) = actual {
            return members
                .iter()
                .all(|m| self.types_compatible_inner(expected, m, unknown_is_absence));
        }

        // Match on `expected` explicitly so that adding a new Type variant causes a compile
        // error here, forcing the developer to decide how it interacts with other types.
        // Variants already handled by early-return guards above are marked unreachable.
        match expected {
            // Caught by early guards above — cannot reach here
            Type::Error | Type::Unknown | Type::Var(_) | Type::Never | Type::Foreign { .. } => {
                unreachable!("handled by early guards in types_compatible")
            }

            Type::Number => matches!(actual, Type::Number | Type::NumberLiteral(_)),
            Type::String => matches!(actual, Type::String | Type::StringLiteral(_)),
            Type::Bool => matches!(actual, Type::Bool | Type::BoolLiteral(_)),
            Type::Unit => matches!(actual, Type::Unit),
            Type::Undefined => matches!(actual, Type::Undefined),
            Type::Null => matches!(actual, Type::Null),
            Type::StringLiteral(s) => matches!(actual, Type::StringLiteral(t) if t == s),
            Type::NumberLiteral(value) => {
                matches!(actual, Type::NumberLiteral(other) if value == other)
            }
            Type::BoolLiteral(value) => {
                matches!(actual, Type::BoolLiteral(other) if value == other)
            }

            Type::Named(exp_name) => match actual {
                Type::Named(act_name) => act_name == exp_name,
                // A TS interface keeps its import name in declarations but
                // accepts object literals structurally. Never open a Tangi
                // struct, a brand or an unrelated same-named local value.
                Type::Record(actual)
                    if self.env.lookup_type(exp_name).is_none()
                        && self.is_imported_name(exp_name) =>
                {
                    matches!(self.env.lookup(exp_name), Some(Type::Record(fields)) if self.records_compatible(fields, actual, unknown_is_absence))
                }
                Type::Union { name, .. } => name == exp_name,
                _ => false,
            },

            Type::Union { name: exp_name, .. } if expected.is_result() => {
                if !actual.is_result() {
                    return false; // already enforced by the early guard above
                }
                let ok_compat = match (expected.result_ok(), actual.result_ok()) {
                    (Some(e), Some(a)) => self.types_compatible_inner(e, a, unknown_is_absence),
                    _ => true,
                };
                let err_compat = match (expected.result_err(), actual.result_err()) {
                    (Some(e), Some(a)) => self.types_compatible_inner(e, a, unknown_is_absence),
                    _ => true,
                };
                ok_compat && err_compat
            }
            Type::Union { .. } if expected.is_option() && actual.is_option() => {
                // None (Option<Unknown>) is compatible with any Option<T>
                if unknown_is_absence && matches!(actual.option_inner(), Some(Type::Unknown)) {
                    return true;
                }
                match (expected.option_inner(), actual.option_inner()) {
                    (Some(e), Some(a)) => self.types_compatible_inner(e, a, unknown_is_absence),
                    _ => true,
                }
            }
            Type::Applied { name, args } => {
                matches!(actual, Type::Applied { name: other, args: actual }
                    if name == other && args.len() == actual.len()
                    && args.iter().zip(actual.iter()).all(|(expected, actual)|
                        self.types_compatible_inner(expected, actual, false)))
            }
            Type::Union {
                name: exp_name,
                variants: expected_variants,
            } => match actual {
                Type::Union { name, variants } => {
                    name == exp_name
                        && expected_variants.len() == variants.len()
                        && expected_variants.iter().all(|(name, fields)| {
                            variants
                                .iter()
                                .find(|(actual, _)| actual == name)
                                .is_some_and(|(_, actual)| {
                                    fields.len() == actual.len()
                                        && fields.iter().zip(actual).all(|(expected, actual)| {
                                            self.types_compatible_inner(expected, actual, false)
                                        })
                                })
                        })
                }
                Type::Named(n) => n == exp_name,
                _ => false,
            },

            Type::Promise(a) => {
                matches!(actual, Type::Promise(b) if self.types_compatible_inner(a, b, unknown_is_absence)
                    || self.types_compatible_inner(&a.awaited_type(), &b.awaited_type(), unknown_is_absence))
            }

            Type::Settable(a) => match actual {
                // Clear/Unchanged (Settable<Unknown>) is compatible with any Settable<T>
                Type::Settable(b) if unknown_is_absence && matches!(**b, Type::Unknown) => true,
                Type::Settable(b) => self.types_compatible_inner(a, b, unknown_is_absence),
                _ => false,
            },

            Type::Array(a) => match actual {
                Type::Array(b) => self.types_compatible_inner(a, b, unknown_is_absence),
                _ => false,
            },

            Type::Map { key: k1, value: v1 } => match actual {
                Type::Map { key: k2, value: v2 } => {
                    self.types_compatible_inner(k1, k2, false)
                        && self.types_compatible_inner(k2, k1, false)
                        && self.types_compatible_inner(v1, v2, false)
                        && self.types_compatible_inner(v2, v1, false)
                }
                _ => false,
            },
            Type::RecordMap { key: k1, value: v1 } => {
                match actual {
                    Type::RecordMap { key: k2, value: v2 } => {
                        self.types_compatible_inner(k1, k2, unknown_is_absence)
                            && self.types_compatible_inner(v1, v2, unknown_is_absence)
                    }
                    Type::Record(fields) => {
                        fn required_present(ty: &Type, fields: &[(String, Type)]) -> bool {
                            match ty {
                                Type::StringLiteral(key) | Type::NumberLiteral(key) => {
                                    fields.iter().any(|(name, _)| name == key)
                                }
                                Type::TsUnion(parts) => {
                                    parts.iter().all(|part| required_present(part, fields))
                                }
                                _ => true,
                            }
                        }
                        required_present(k1, fields)
                        && fields.iter().all(|(name, value)| {
                            // Foreign projections also expose inherited methods.
                            // They aren't entries in a finite-key dictionary.
                            if is_implicit_object_method(name)
                                && matches!(value, Type::Function { params, .. } if params.is_empty())
                                && !self.types_compatible_inner(k1, &Type::StringLiteral(name.clone()), unknown_is_absence)
                            {
                                return true;
                            }
                            let key = if matches!(k1.as_ref(), Type::Number)
                                && name.parse::<f64>().is_ok()
                            {
                                Type::NumberLiteral(name.clone())
                            } else {
                                Type::StringLiteral(name.clone())
                            };
                            self.types_compatible_inner(k1, &key, unknown_is_absence)
                                && self.types_compatible_inner(v1, value, unknown_is_absence)
                        })
                    }
                    _ => false,
                }
            }

            Type::Set { element: e1 } => match actual {
                Type::Set { element: e2 } => {
                    self.types_compatible_inner(e1, e2, unknown_is_absence)
                }
                _ => false,
            },

            Type::Tuple(a) => match actual {
                Type::Tuple(b) => {
                    a.len() == b.len()
                        && a.iter()
                            .zip(b.iter())
                            .all(|(x, y)| self.types_compatible_inner(x, y, unknown_is_absence))
                }
                _ => false,
            },

            Type::Function {
                params: p1,
                return_type: r1,
                required_params: required1,
            } => match actual {
                Type::Function {
                    params: p2,
                    return_type: r2,
                    required_params: required2,
                } => {
                    if let Some(rigid) = self.rigid_callable_signature(expected) {
                        let implementation = self.align_callable_implementation(actual);
                        return self.types_compatible_inner(&rigid, &implementation, false);
                    }
                    Type::function_required(p2, *required2)
                        <= Type::function_required(p1, *required1)
                        && self.function_parameter_contract(
                            p1,
                            p2,
                            Type::function_required(p2, *required2),
                            unknown_is_absence,
                        )
                        && (matches!(r1.as_ref(), Type::Unit)
                            || self.types_compatible_inner(r1, r2, unknown_is_absence))
                }
                _ => false,
            },

            // TsUnion as expected: actual must match at least one member.
            // TsUnion as actual is handled by the early exit above.
            Type::TsUnion(exp_members) => match actual {
                Type::TsUnion(act_members) => act_members.iter().all(|a| {
                    exp_members
                        .iter()
                        .any(|e| self.types_compatible_inner(e, a, unknown_is_absence))
                }),
                _ => exp_members
                    .iter()
                    .any(|m| self.types_compatible_inner(m, actual, unknown_is_absence)),
            },

            Type::Record(fields_a) => match actual {
                Type::Record(fields_b) => {
                    self.records_compatible(fields_a, fields_b, unknown_is_absence)
                }
                _ => false,
            },

            // Opaque is never constructed by the checker (opaque types use Type::Named
            // with the `info.opaque` flag). Listed explicitly to enforce exhaustiveness.
            Type::Opaque { name: exp_name, .. } => {
                matches!(actual, Type::Opaque { name: act_name, .. } if act_name == exp_name)
            }
        }
    }
}
