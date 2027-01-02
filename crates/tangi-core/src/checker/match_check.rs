use std::sync::Arc;

use super::{
    Checker, ErrorCode, LiteralPattern, MatchArm, Pattern, PatternKind, Span, StringPatternSegment,
    Type, VariantPatternFields,
};

// ── Match Exhaustiveness (delegated to exhaustiveness module) ────

impl Checker {
    pub(super) fn structural_pattern_matches(
        &self,
        pattern: &Pattern,
        ty: &Type,
        covers: bool,
    ) -> bool {
        let ty = self.env.resolve_to_concrete(ty);
        match (&pattern.kind, &ty) {
            (PatternKind::Wildcard | PatternKind::Binding(_), _)
            | (PatternKind::Literal(LiteralPattern::Null), Type::Null) => true,
            (_, Type::TsUnion(members)) => {
                if covers {
                    members
                        .iter()
                        .all(|member| self.structural_pattern_matches(pattern, member, true))
                } else {
                    members
                        .iter()
                        .any(|member| self.structural_pattern_matches(pattern, member, false))
                }
            }
            (PatternKind::Record { fields }, Type::Record(members)) => {
                fields.iter().all(|(key, pattern)| {
                    members
                        .iter()
                        .find(|(name, _)| name == key)
                        .map_or(!covers, |(_, ty)| {
                            // Option fields may be absent, even when their payload matches.
                            (!covers || !ty.is_option())
                                && self.structural_pattern_matches(pattern, ty, covers)
                        })
                })
            }
            (
                PatternKind::Variant { name, fields },
                Type::Union {
                    name: owner,
                    variants,
                },
            ) => {
                let variant = name.rsplit('.').next().unwrap_or(name);
                let Some((_, payload)) = variants.iter().find(|(name, _)| name == variant) else {
                    return false;
                };
                let labels = self.lookup_declared_field_names(owner, variant);
                (!covers || variants.len() == 1)
                    && fields.entries().all(|(index, label, pattern)| {
                        let index = label.map_or(Some(index), |label| {
                            labels
                                .as_ref()?
                                .iter()
                                .position(|name| name.as_deref() == Some(label))
                        });
                        index
                            .and_then(|index| payload.get(index))
                            .is_some_and(|ty| self.structural_pattern_matches(pattern, ty, covers))
                    })
            }
            (PatternKind::Tuple(patterns), Type::Tuple(items)) => {
                patterns.len() == items.len()
                    && patterns
                        .iter()
                        .zip(items)
                        .all(|(pattern, ty)| self.structural_pattern_matches(pattern, ty, covers))
            }
            (PatternKind::Array { elements, rest }, Type::Array(inner)) => {
                (!covers || (elements.is_empty() && rest.is_some()))
                    && elements
                        .iter()
                        .all(|pattern| self.structural_pattern_matches(pattern, inner, covers))
            }
            (PatternKind::StringPattern { .. }, Type::String | Type::StringLiteral(_))
            | (PatternKind::Range { .. }, Type::Number | Type::NumberLiteral(_)) => !covers,
            (PatternKind::Literal(LiteralPattern::String(value)), Type::StringLiteral(literal)) => {
                value == literal
            }
            (PatternKind::Literal(LiteralPattern::Number(value)), Type::NumberLiteral(literal)) => {
                value.replace('_', "") == *literal
            }
            (PatternKind::Literal(LiteralPattern::Bool(value)), Type::BoolLiteral(literal)) => {
                value == literal
            }
            (PatternKind::Literal(LiteralPattern::String(_)), Type::String)
            | (PatternKind::Literal(LiteralPattern::Number(_)), Type::Number)
            | (PatternKind::Literal(LiteralPattern::Bool(_)), Type::Bool)
            | (
                _,
                Type::Unknown
                | Type::Error
                | Type::Foreign { .. }
                | Type::Var(_)
                | Type::Named(_)
                | Type::Applied { .. },
            ) => !covers,
            _ => false,
        }
    }

    fn structural_pattern_field(&mut self, ty: &Type, field: &str, span: Span) -> Type {
        let ty = self.resolve_type_to_concrete(ty);
        match ty {
            Type::TsUnion(members) => {
                let fields: Vec<Type> = members
                    .iter()
                    .map(|member| self.structural_pattern_field(member, field, span))
                    .collect();
                if fields.iter().any(|ty| matches!(ty, Type::Unknown)) {
                    Type::Unknown
                } else {
                    Self::union_members(fields)
                }
            }
            Type::Record(fields) => fields
                .into_iter()
                .find(|(name, _)| name == field)
                .map_or(Type::Unknown, |(_, ty)| ty),
            Type::Unknown | Type::Error => ty,
            _ => self.resolve_member_type(&ty, field, span),
        }
    }

    pub(super) fn check_match_exhaustiveness(
        &mut self,
        subject_ty: &Type,
        arms: &[MatchArm],
        span: Span,
    ) {
        let resolve_named = |ty: &Type| self.env.resolve_to_concrete(ty);
        let diagnostics = crate::exhaustiveness::check_match_exhaustiveness(
            subject_ty,
            arms,
            span,
            &resolve_named,
            &|owner, variant| {
                self.lookup_declared_field_names(owner, variant)?
                    .into_iter()
                    .collect()
            },
        );
        for diag in diagnostics {
            self.problems.push(diag);
        }
    }

    // ── Pattern Checking ─────────────────────────────────────────

    pub(super) fn check_arm_pattern(&mut self, pattern: &Pattern, subject_ty: &Type) {
        self.check_pattern(pattern, subject_ty, true);
    }

    #[allow(clippy::too_many_lines)]
    #[allow(clippy::cognitive_complexity)]
    fn check_pattern(&mut self, pattern: &Pattern, subject_ty: &Type, whole_arm: bool) {
        if matches!(
            pattern.kind,
            PatternKind::Variant { .. } | PatternKind::Record { .. }
        ) && let Type::Applied { name, .. } | Type::Named(name) = subject_ty
            && !self.local_type_names.contains(name)
            && self.env.lookup_type(name).is_some_and(|info| info.opaque)
        {
            self.emit_error(
                format!(
                    "cannot destructure opaque type `{subject_ty}` outside its defining module"
                ),
                pattern.span,
                ErrorCode::TypeMismatch,
                "opaque representation is private",
            );
            return;
        }
        // Resolve Named types to their actual definitions via the type namespace for
        // structural checking (variant matching, field access, etc.). Keep the original
        // Named type for bindings so hover shows the declared type name, not expanded fields.
        // Keep Named if the resolved type is Unknown (foreign npm types with no definition).
        let resolved_ty;
        let binding_ty = subject_ty; // original type, used for env binding
        let resolved_subject = subject_ty.resolved();
        let subject_ty = &resolved_subject;
        let subject_ty = if matches!(subject_ty, Type::Named(_) | Type::Applied { .. }) {
            let concrete = self.resolve_type_to_concrete(subject_ty);
            if matches!(concrete, Type::Unknown) {
                subject_ty
            } else {
                resolved_ty = concrete;
                &resolved_ty
            }
        } else {
            subject_ty
        };

        // Descendants of a rejected constructor must retain the error marker.
        // Unknown would make a guard on a nested binding fail a second time.
        let fallback = if matches!(subject_ty, Type::Error) {
            &Type::Error
        } else {
            &Type::Unknown
        };
        match &pattern.kind {
            PatternKind::Wildcard => {}
            PatternKind::Literal(lit) | PatternKind::Range { start: lit, .. } => {
                if !matches!(
                    subject_ty,
                    Type::Unknown | Type::Error | Type::Foreign { .. }
                ) {
                    if matches!(lit, LiteralPattern::Null) && matches!(subject_ty, Type::Var(_)) {
                        self.emit_error(
                            "null pattern cannot exhaust an unconstrained type",
                            pattern.span,
                            ErrorCode::LiteralPatternMismatch,
                            "use a nullable type annotation and a catch-all for other values",
                        );
                        return;
                    }
                    let literal_ty = match lit {
                        LiteralPattern::Null => Type::Null,
                        LiteralPattern::Bool(value) => Type::BoolLiteral(*value),
                        LiteralPattern::Number(value) => {
                            Type::NumberLiteral(value.replace('_', ""))
                        }
                        LiteralPattern::String(value) => Type::StringLiteral(value.clone()),
                    };
                    let compatible = self.types_compatible(subject_ty, &literal_ty);
                    if !compatible {
                        let lit_desc = match lit {
                            LiteralPattern::Null => "null",
                            LiteralPattern::Bool(_) => "boolean",
                            LiteralPattern::Number(_) => "number",
                            LiteralPattern::String(_) => "string",
                        };
                        let kind = if matches!(pattern.kind, PatternKind::Range { .. }) {
                            "range"
                        } else {
                            "literal"
                        };
                        self.emit_error_with_help(
                            format!("{lit_desc} {kind} pattern used on type `{subject_ty}`"),
                            pattern.span,
                            ErrorCode::LiteralPatternMismatch,
                            format!("expected `{subject_ty}`, found {lit_desc}"),
                            format!("use a `{subject_ty}` pattern or a `_` catch-all"),
                        );
                    }
                }
            }
            PatternKind::Variant { name, fields } => {
                if let Some((owner, variant)) = name.split_once('.') {
                    self.unused.used_names.insert(owner.to_owned());
                    let qualified = self.resolve_type_to_concrete(&Type::Named(owner.to_owned()));
                    let valid = matches!(&qualified, Type::Union { name: qualified_owner, variants }
                        if variants.iter().any(|(name, _)| name == variant)
                        && !matches!(subject_ty, Type::Union { name: subject_owner, .. } if subject_owner != qualified_owner));
                    if !valid {
                        self.emit_error(
                            format!("variant `{name}` does not belong to type `{subject_ty}`"),
                            pattern.span,
                            ErrorCode::TypeMismatch,
                            "qualified variant does not match the subject type",
                        );
                        for pat in fields.patterns() {
                            self.check_pattern(pat, &Type::Error, false);
                        }
                        return;
                    }
                }
                let name = name.rsplit('.').next().unwrap_or(name);
                let mut handled = false;
                if let Type::Union {
                    name: union_name,
                    variants,
                    ..
                } = subject_ty
                    && let Some((_, field_types)) = variants.iter().find(|(n, _)| n == name)
                {
                    let declared_field_names = self.lookup_declared_field_names(union_name, name);
                    self.check_variant_pattern_shape(
                        name,
                        fields,
                        declared_field_names.as_deref(),
                        pattern.span,
                    );
                    if fields.len() != field_types.len() {
                        self.emit_error_with_help(
                            format!(
                                "variant `{name}` pattern has {} field(s), but the variant has {}",
                                fields.len(),
                                field_types.len()
                            ),
                            pattern.span,
                            ErrorCode::VariantPatternArity,
                            "wrong number of fields",
                            format!(
                                "adjust the pattern to match all {} field(s) of `{name}`",
                                field_types.len()
                            ),
                        );
                    }
                    self.check_variant_pattern_fields(
                        fields,
                        field_types,
                        declared_field_names.as_deref(),
                    );
                    handled = true;
                }
                // Known structural and scalar subjects cannot match an unrelated
                // constructor. Keep foreign and unresolved subjects permissive.
                if !handled
                    && (matches!(
                        subject_ty,
                        Type::Record(_)
                            | Type::Union { .. }
                            | Type::Bool
                            | Type::Number
                            | Type::String
                            | Type::StringLiteral(_)
                            | Type::Tuple(_)
                            | Type::Array(_)
                            | Type::Map { .. }
                            | Type::RecordMap { .. }
                            | Type::Set { .. }
                            | Type::Promise(_)
                            | Type::Function { .. }
                            | Type::Unit
                            | Type::Undefined
                            | Type::Null
                            | Type::TsUnion(_)
                    ) || matches!(
                        name,
                        crate::type_layout::VARIANT_OK | crate::type_layout::VARIANT_ERR
                    ))
                    && !matches!(subject_ty, Type::Error | Type::Var(_))
                {
                    self.emit_error_with_help(
                        format!("variant `{name}` does not belong to type `{subject_ty}`"),
                        pattern.span,
                        ErrorCode::TypeMismatch,
                        "variant pattern does not match the subject type",
                        if matches!(subject_ty, Type::Record(_)) {
                            "match the fields of the record directly"
                        } else if matches!(
                            name,
                            crate::type_layout::VARIANT_OK | crate::type_layout::VARIANT_ERR
                        ) {
                            "match Ok/Err on a Result; relative TypeScript calls return values directly. Use `parse<T>(value)` to validate data first"
                        } else {
                            "use a constructor belonging to the subject type, or a `_` catch-all"
                        },
                    );
                    for pat in fields.patterns() {
                        self.check_pattern(pat, &Type::Error, false);
                    }
                    return;
                }
                // Unknown subjects still register bindings for error recovery.
                if !handled {
                    for pat in fields.patterns() {
                        self.check_pattern(pat, fallback, false);
                    }
                }
            }
            PatternKind::Record { fields } => {
                let ty = self.env.resolve_to_concrete(subject_ty);
                let ty = if let Type::TsUnion(members) = ty {
                    Self::union_members(
                        members
                            .into_iter()
                            .filter(|member| {
                                self.structural_pattern_matches(pattern, member, false)
                            })
                            .collect(),
                    )
                } else {
                    ty
                };
                for (field, pat) in fields {
                    let field_ty = self.structural_pattern_field(&ty, field, pat.span);
                    self.check_pattern(pat, &field_ty, false);
                }
            }
            PatternKind::StringPattern { segments } => {
                // String patterns require the subject to be a string type
                if !matches!(subject_ty, Type::String | Type::Unknown | Type::Error) {
                    self.emit_error(
                        format!("string pattern used on non-string type `{subject_ty}`"),
                        pattern.span,
                        ErrorCode::StringPatternOnNonString,
                        "expected string type",
                    );
                }
                // Bind all captured variables as string
                for segment in segments {
                    if let StringPatternSegment::Capture(name) = segment {
                        self.env.define_with_span(name, Type::String, pattern.span);
                        self.name_types.insert(name.clone(), "string".to_string());
                    }
                }
            }
            PatternKind::Binding(name) => {
                // A captured payload (e.g. Some(enabled)) doesn't catch every arm.
                if whole_arm && name != "_" && !matches!(subject_ty, Type::Unknown) {
                    let hint = match subject_ty {
                        Type::Bool => Some("use `true`, `false`, or `_` to match booleans"),
                        _ if subject_ty.is_option() => {
                            Some("use `Some(...)`, `None`, or `_` to match options")
                        }
                        Type::Settable(_) => Some(
                            "use `Value(...)`, `Clear`, `Unchanged`, or `_` to match settable types",
                        ),
                        Type::Union { .. } => Some("use variant names or `_` to match union types"),
                        _ if subject_ty.is_string_literal_union() => {
                            Some("use string literals or `_` to match string unions")
                        }
                        _ => None,
                    };
                    if let Some(help) = hint {
                        self.emit_warning_with_help(
                            format!(
                                "`{name}` binds the entire value as a catch-all on type `{subject_ty}`",
                            ),
                            pattern.span,
                            ErrorCode::SuspiciousBinding,
                            "this name captures the matched value, it doesn't check it",
                            help,
                        );
                    }
                }
                self.env
                    .define_with_span(name, binding_ty.clone(), pattern.span);
                self.name_types.insert(name.clone(), binding_ty.to_string());
            }
            PatternKind::Tuple(patterns) => {
                if let Type::Tuple(types) = subject_ty {
                    if patterns.len() != types.len() {
                        self.emit_error_with_help(
                            format!(
                                "tuple pattern has {} element(s), but the matched tuple has {}",
                                patterns.len(),
                                types.len()
                            ),
                            pattern.span,
                            ErrorCode::TuplePatternArity,
                            "wrong number of elements",
                            format!(
                                "adjust the pattern to match all {} elements of the tuple",
                                types.len()
                            ),
                        );
                    }
                    for (i, pat) in patterns.iter().enumerate() {
                        let ty = types.get(i).unwrap_or(&Type::Unknown);
                        self.check_pattern(pat, ty, false);
                    }
                } else {
                    if !matches!(
                        subject_ty,
                        Type::Unknown | Type::Error | Type::Var(_) | Type::Foreign { .. }
                    ) {
                        self.emit_error_with_help(
                            format!("tuple pattern used on non-tuple type `{subject_ty}`"),
                            pattern.span,
                            ErrorCode::TypeMismatch,
                            "expected a tuple",
                            "match the value with a pattern for its type instead",
                        );
                    }
                    for pat in patterns {
                        self.check_pattern(pat, fallback, false);
                    }
                }
            }
            PatternKind::Array { elements, rest } => {
                if !matches!(
                    subject_ty,
                    Type::Array(_)
                        | Type::Unknown
                        | Type::Foreign { .. }
                        | Type::Error
                        | Type::Var(_)
                ) {
                    self.emit_error_with_help(
                        format!("array pattern used on non-array type `{subject_ty}`"),
                        pattern.span,
                        ErrorCode::TypeMismatch,
                        "expected an array type",
                        "use a pattern matching the subject type, or a `_` catch-all",
                    );
                }
                // Determine element type from subject
                let elem_ty = match subject_ty {
                    Type::Array(inner) => inner.as_ref(),
                    _ => fallback,
                };

                // Bind each element pattern
                for pat in elements {
                    self.check_pattern(pat, elem_ty, false);
                }

                // Bind rest as array of same element type
                if let Some(name) = rest
                    && name != "_"
                {
                    let rest_ty = if matches!(subject_ty, Type::Array(_) | Type::Error) {
                        subject_ty.clone()
                    } else {
                        Type::Array(Arc::new(Type::Unknown))
                    };
                    self.env
                        .define_with_span(name, rest_ty.clone(), pattern.span);
                    self.name_types.insert(name.clone(), rest_ty.to_string());
                }
            }
        }
    }

    /// Enforce that the pattern's field-list shape matches the variant's
    /// declaration: positional patterns on `Variant(...)` variants, named
    /// patterns on `Variant { ... }` variants. Reports a single diagnostic on
    /// mismatch; field-level checking still runs so downstream bindings are
    /// registered. `declared_names` is `Some` when the variant was found in
    /// the type namespace; `None` for foreign unions where no shape check
    /// applies.
    fn check_variant_pattern_shape(
        &mut self,
        variant_name: &str,
        fields: &VariantPatternFields,
        declared_names: Option<&[Option<String>]>,
        span: Span,
    ) {
        let Some(declared) = declared_names else {
            return;
        };
        // Unit variants have no fields — shape is vacuous on either side.
        if declared.is_empty() && fields.is_empty() {
            return;
        }
        let declared_named = !declared.is_empty() && declared.iter().all(Option::is_some);
        let pattern_named = matches!(fields, VariantPatternFields::Named(_));
        if pattern_named == declared_named {
            return;
        }
        let (msg, help) = if declared_named {
            (
                format!(
                    "variant `{variant_name}` has named fields; pattern must use `{variant_name} {{ ... }}` shape"
                ),
                format!(
                    "use `{variant_name} {{ field, ... }}` or `{variant_name} {{ field: pattern, ... }}`"
                ),
            )
        } else {
            (
                format!(
                    "variant `{variant_name}` has positional fields; pattern must use `{variant_name}(...)` shape"
                ),
                format!("use `{variant_name}(pattern, ...)` to destructure positionally"),
            )
        };
        self.emit_error_with_help(
            msg,
            span,
            ErrorCode::VariantPatternArity,
            "wrong pattern shape",
            help,
        );
    }

    /// Recursively check nested patterns against their expected types. Named
    /// patterns pair field-name to type via `declared_names`; positional
    /// patterns pair by index.
    fn check_variant_pattern_fields(
        &mut self,
        fields: &VariantPatternFields,
        field_types: &[Type],
        declared_names: Option<&[Option<String>]>,
    ) {
        match fields {
            VariantPatternFields::Positional(pats) => {
                for (i, pat) in pats.iter().enumerate() {
                    let ty = field_types.get(i).unwrap_or(&Type::Unknown);
                    self.check_pattern(pat, ty, false);
                }
            }
            VariantPatternFields::Named(named) => {
                let mut seen = std::collections::HashSet::new();
                for (name, pat) in named {
                    if !seen.insert(name.as_str()) {
                        self.emit_error_with_help(
                            format!("duplicate field `{name}` in variant pattern"),
                            pat.span,
                            ErrorCode::DuplicateField,
                            "field is matched more than once",
                            "match each declared field exactly once; use `field: binding` to rename a binding",
                        );
                    }
                    if let Some(names) = declared_names
                        && names.iter().all(Option::is_some)
                        && !names
                            .iter()
                            .any(|label| label.as_deref() == Some(name.as_str()))
                    {
                        let available = || {
                            names.iter().filter_map(Option::as_deref).filter(|label| {
                                !named.iter().any(|(supplied, _)| supplied == label)
                            })
                        };
                        let help = match crate::suggestions::spelling(name, available()) {
                            crate::suggestions::Spelling::Unique(label) => {
                                format!(
                                    "did you mean field `{label}`? Rename the label, keeping its pattern"
                                )
                            }
                            crate::suggestions::Spelling::Ambiguous
                            | crate::suggestions::Spelling::Absent => {
                                let labels = available()
                                    .map(|label| format!("`{label}`"))
                                    .collect::<Vec<_>>()
                                    .join(", ");
                                if labels.is_empty() {
                                    "all declared fields are already matched; remove the extra label".into()
                                } else {
                                    format!("use a declared field label: {labels}")
                                }
                            }
                        };
                        self.emit_error_with_help(
                            format!("unknown field `{name}` in variant pattern"),
                            pat.span,
                            ErrorCode::UnknownField,
                            "field is not declared by this variant",
                            help,
                        );
                    }
                    let ty = declared_names
                        .and_then(|names| {
                            names
                                .iter()
                                .position(|n| n.as_deref() == Some(name.as_str()))
                        })
                        .and_then(|i| field_types.get(i))
                        .unwrap_or(&Type::Unknown);
                    self.check_pattern(pat, ty, false);
                }
            }
        }
    }

    /// Look up the declared field names for a variant, keyed by its parent
    /// union. `O(1)` in the number of types (direct HashMap lookup). Each
    /// entry is `Some(name)` for a named field, `None` for a positional one —
    /// callers derive the variant's shape from whether every entry is `Some`.
    fn lookup_declared_field_names(
        &self,
        union_name: &str,
        variant_name: &str,
    ) -> Option<Vec<Option<String>>> {
        use crate::parser::ast::TypeDef;
        let mut name = union_name;
        let mut visited = std::collections::HashSet::new();
        while visited.insert(name) {
            match &self.env.lookup_type(name)?.def {
                TypeDef::Union(variants) => {
                    let variant = variants.iter().find(|v| v.name == variant_name)?;
                    return Some(variant.fields.iter().map(|f| f.name.clone()).collect());
                }
                TypeDef::Alias(super::TypeExpr {
                    kind: super::TypeExprKind::Named { name: target, .. },
                    ..
                }) => name = target,
                _ => return None,
            }
        }
        None
    }
}
