use std::sync::Arc;

use super::{
    Checker, ErrorCode, HashMap, Span, Type, TypeExpr, TypeExprKind, expr, type_layout, type_var,
};

pub(super) const TYPE_STRUCTURE_BUDGET: usize = 4096;
const TYPE_STRUCTURE_DEPTH: usize = 64;

enum NativeIntersectionError {
    Disjoint,
    Complexity,
}

#[derive(PartialEq, Eq)]
struct ErasedApplication {
    name: String,
    // Erased payloads observe only presence and null, not the full argument
    // structure. In particular, Array<T> and Array<Array<T>> are equivalent.
    arguments: Vec<(bool, bool)>,
}

pub(super) fn has_explicit_null(ty: &Type) -> bool {
    match ty {
        Type::Null => true,
        Type::TsUnion(members) => members.iter().any(has_explicit_null),
        _ => false,
    }
}

// Charge logical structure, including shared Arc children and pending
// substitutions, before any expanded record is allocated.
fn charge_type_structure(ty: &Type, remaining: &mut usize) -> bool {
    charge_substituted_type_structure(ty, remaining, &HashMap::new(), 0)
}

pub(super) fn charge_substituted_type_structure(
    ty: &Type,
    remaining: &mut usize,
    substitutions: &HashMap<String, Type>,
    depth: usize,
) -> bool {
    if depth >= TYPE_STRUCTURE_DEPTH {
        return false;
    }
    if let Type::Named(name) = ty
        && let Some(replacement) = substitutions.get(name)
    {
        // A replacement is in caller scope; do not substitute its names again.
        return charge_substituted_type_structure(replacement, remaining, &HashMap::new(), depth);
    }
    let Some(next) = remaining.checked_sub(1) else {
        return false;
    };
    *remaining = next;
    let mut child =
        |ty: &Type| charge_substituted_type_structure(ty, remaining, substitutions, depth + 1);
    match ty {
        Type::Array(inner)
        | Type::Promise(inner)
        | Type::Settable(inner)
        | Type::Opaque { base: inner, .. }
        | Type::Set { element: inner } => child(inner),
        Type::Map { key, value } | Type::RecordMap { key, value } => child(key) && child(value),
        Type::Tuple(parts) | Type::TsUnion(parts) => parts.iter().all(child),
        Type::Record(fields) => fields.iter().all(|(_, field)| child(field)),
        Type::Union { variants, .. } => variants
            .iter()
            .all(|(_, fields)| fields.iter().all(&mut child)),
        Type::Function {
            params,
            return_type,
            ..
        } => params.iter().all(&mut child) && child(return_type),
        Type::Applied { args, .. } | Type::Foreign { args, .. } => args.iter().all(child),
        Type::Var(var) => match type_var::snapshot(var) {
            type_var::TypeVar::Link { type_ } => child(&type_),
            type_var::TypeVar::Unbound { .. } | type_var::TypeVar::Generic { .. } => true,
        },
        Type::Number
        | Type::String
        | Type::Bool
        | Type::Undefined
        | Type::Null
        | Type::Named(_)
        | Type::StringLiteral(_)
        | Type::NumberLiteral(_)
        | Type::BoolLiteral(_)
        | Type::Unknown
        | Type::Error
        | Type::Unit
        | Type::Never => true,
    }
}

impl Checker {
    pub(super) fn input_fields(&self, ty: &Type) -> Option<Vec<(String, Type, bool)>> {
        let unfolded;
        let ty = match ty {
            Type::Named(name) | Type::Applied { name, .. }
                if !name.ends_with(".Input")
                    && self.env.lookup_type(name).is_some_and(|info| {
                        !info.opaque
                            && !info.attrs.brand
                            && matches!(info.def, super::TypeDef::Alias(_))
                    }) =>
            {
                unfolded = self.env.resolve_to_concrete(ty);
                &unfolded
            }
            _ => ty,
        };
        let Type::Applied { name, args } = ty else {
            return None;
        };
        let owner = name.strip_suffix(".Input")?;
        let info = self.env.lookup_type(owner)?;
        let fields = crate::record_resolution::fields(owner, |name| {
            self.env
                .lookup_type(name)
                .filter(|info| !info.opaque)
                .map(|info| (info.type_params.clone(), info.def.clone()))
        })?;
        Some(
            fields
                .into_iter()
                .map(|field| {
                    let ty = expr::simple_resolve_type_expr(&field.type_ann);
                    let ty = super::type_var::substitute_params(&ty, &info.type_params, args);
                    let optional = field.default.is_some() || field.type_ann.is_option_field();
                    (field.name, ty, optional)
                })
                .collect(),
        )
    }

    pub(super) fn input_concrete(&self, ty: &Type) -> Option<Type> {
        Some(Type::Record(
            self.input_fields(ty)?
                .into_iter()
                .map(|(name, ty, optional)| {
                    (
                        name,
                        if optional && !ty.is_option() {
                            Type::option_of(ty)
                        } else {
                            ty
                        },
                    )
                })
                .collect(),
        ))
    }

    pub(crate) fn resolve_type(&mut self, type_expr: &TypeExpr) -> Type {
        if self.type_resolution_depth == 0 {
            self.type_resolution_budget = Some(TYPE_STRUCTURE_BUDGET);
            self.type_resolution_span = type_expr.span;
            self.literal_projections.clear();
        }
        let Some(remaining) = self.type_resolution_budget.as_mut() else {
            return Type::Error;
        };
        if *remaining == 0 || self.type_resolution_depth >= TYPE_STRUCTURE_DEPTH {
            return self.type_expansion_error(type_expr.span);
        }
        *remaining -= 1;
        self.type_resolution_depth += 1;
        let resolved = self.resolve_type_inner(type_expr);
        self.type_resolution_depth -= 1;
        resolved
    }

    pub(super) fn specialize_type_definition(
        &mut self,
        name: &str,
        info: super::TypeInfo,
        args: Vec<Type>,
    ) -> Type {
        let cache_alias = !self.registering_types
            && info.type_params.is_empty()
            && !info.opaque
            && !info.attrs.brand
            && matches!(info.def, super::TypeDef::Alias(_));
        // Resolve arguments in caller scope before entering the declaration.
        // Box<Box<T>> is finite; Node<T> in Node's own fields is a back-edge.
        self.expanding_types.push(name.to_owned());
        let previous = std::mem::replace(
            &mut self.active_type_params,
            info.type_params.into_iter().zip(args).collect(),
        );
        let resolved = match &info.def {
            super::TypeDef::Record(entries)
                if entries
                    .iter()
                    .all(|entry| matches!(entry, super::RecordEntry::Field(_))) =>
            {
                Type::Record(
                    entries
                        .iter()
                        .filter_map(|entry| {
                            if let super::RecordEntry::Field(field) = entry {
                                Some((field.name.clone(), self.resolve_type(&field.type_ann)))
                            } else {
                                None
                            }
                        })
                        .collect(),
                )
            }
            super::TypeDef::Union(variants) => Type::Union {
                name: name.to_string(),
                variants: variants
                    .iter()
                    .map(|variant| {
                        (
                            variant.name.clone(),
                            variant
                                .fields
                                .iter()
                                .map(|field| self.resolve_type(&field.type_ann))
                                .collect(),
                        )
                    })
                    .collect(),
            },
            super::TypeDef::Alias(alias) => self.resolve_type(alias),
            _ => Type::Named(name.to_string()),
        };
        self.active_type_params = previous;
        self.expanding_types.pop();
        if cache_alias && resolved != Type::Named(name.to_owned()) && !resolved.is_undetermined() {
            self.env.cache_type_alias(name, resolved.clone());
        }
        resolved
    }

    fn type_expansion_error(&mut self, span: Span) -> Type {
        if self.type_resolution_budget.take().is_some() {
            let span = if self.type_resolution_depth == 0 {
                span
            } else {
                self.type_resolution_span
            };
            self.report_type_expansion_error(span);
        }
        Type::Error
    }

    pub(super) fn report_type_expansion_error(&mut self, span: Span) -> Type {
        let context = self
            .expanding_types
            .iter()
            .rev()
            .take(4)
            .rev()
            .map(|name| name.rsplit("::").next().unwrap_or(name))
            .collect::<Vec<_>>()
            .join(" → ");
        let label = if context.is_empty() {
            "reduce nested or branching generic type expansion".to_owned()
        } else {
            format!("reduce nested or branching expansion in {context}")
        };
        self.emit_error(
            "type expansion exceeds the structural complexity budget",
            span,
            ErrorCode::TypeMismatch,
            label,
        );
        Type::Error
    }

    fn resolve_type_inner(&mut self, type_expr: &TypeExpr) -> Type {
        match &type_expr.kind {
            TypeExprKind::Named {
                name,
                type_args,
                bounds,
            } => self.resolve_named_expression(name, type_args, bounds, type_expr.span),
            TypeExprKind::Record(fields) => {
                let mut field_types = Vec::new();
                for field in fields {
                    let requirement = self.resolve_type(&field.type_ann);
                    if !self.merge_native_requirement(
                        &mut field_types,
                        field.name.clone(),
                        requirement,
                        type_expr.span,
                    ) {
                        return Type::Error;
                    }
                }
                Type::Record(field_types)
            }
            TypeExprKind::Function {
                params,
                return_type,
                type_params,
            } => {
                let outer = self.active_type_params.clone();
                let generics = type_params
                    .iter()
                    .map(|p| self.method_param(&p.name))
                    .collect::<Vec<_>>();
                self.register_generic_metadata("<callable>", type_params, &[], type_expr.span);
                let defaults = self
                    .fn_generic_defaults
                    .remove("<callable>")
                    .unwrap_or_default();
                let mut saw_optional = false;
                let param_types = params
                    .iter()
                    .enumerate()
                    .map(|(index, p)| {
                        if (saw_optional && !p.optional && !p.rest)
                            || (p.rest && (index + 1 != params.len() || p.optional))
                        {
                            self.emit_error(
                                "invalid callable parameter order",
                                p.span,
                                ErrorCode::TypeMismatch,
                                "put required parameters first and a single rest parameter last",
                            );
                        }
                        saw_optional |= p.optional;
                        let ty = self.resolve_type(&p.type_ann);
                        if p.rest { Type::rest(ty) } else { ty }
                    })
                    .collect();
                let ret = self.resolve_type(return_type);
                let required_params = params.iter().take_while(|p| !p.optional && !p.rest).count();
                let signature = Type::Function {
                    params: param_types,
                    return_type: Arc::new(ret),
                    required_params,
                };
                if let Some(id) = generics.first().and_then(Type::var_id) {
                    self.callable_generics
                        .insert(id, (signature.clone(), generics, defaults));
                }
                self.active_type_params = outer;
                signature
            }
            TypeExprKind::Array(inner) => Type::Array(Arc::new(self.resolve_type(inner))),
            TypeExprKind::Tuple(types) => {
                Type::Tuple(types.iter().map(|t| self.resolve_type(t)).collect())
            }
            TypeExprKind::Intersection(types) => {
                let resolved: Vec<_> = types
                    .iter()
                    .map(|member| self.resolve_type(member))
                    .collect();
                if resolved.iter().any(Type::is_foreign)
                    || self.is_foreign_contract(&crate::parser::ast::type_expr_to_string(type_expr))
                {
                    // A foreign operand owns the entire intersection, including
                    // nullable distribution and conditional/brand requirements.
                    return Type::foreign(crate::parser::ast::type_expr_to_string(type_expr));
                }
                if !resolved.is_empty()
                    && resolved.iter().all(|member| {
                        matches!(member, Type::Function { .. })
                            || member.overload_signatures().is_some()
                    })
                {
                    let mut signatures = Vec::new();
                    for member in resolved {
                        if let Some(arms) = member.overload_signatures() {
                            signatures.extend_from_slice(arms);
                        } else {
                            signatures.push(member);
                        }
                    }
                    return Type::overloaded(signatures);
                }
                // Nullable intersections require distribution and elimination
                // of impossible members; retaining one operand is unsound.
                let mut fields = Vec::new();
                let mut all_records = true;
                let mut readonly = false;
                for ty in &resolved {
                    let nominal = match ty {
                        Type::Named(name) | Type::Applied { name, .. } => self
                            .env
                            .lookup_type(name)
                            .is_some_and(|info| info.opaque || info.attrs.brand),
                        Type::Opaque { .. } => true,
                        _ => false,
                    };
                    let concrete = if nominal {
                        ty.clone()
                    } else {
                        self.env.resolve_to_concrete(ty)
                    };
                    let concrete = if let Some(inner) = concrete.readonly_inner() {
                        readonly = true;
                        inner.clone()
                    } else {
                        concrete
                    };
                    if types.len() > 1 && has_explicit_null(&concrete) {
                        self.emit_error(
                            "nullable intersections are not supported",
                            type_expr.span,
                            ErrorCode::TypeMismatch,
                            "intersect the non-null record types first, then add `| null`",
                        );
                        return Type::Error;
                    }
                    if all_records {
                        match concrete {
                            Type::Record(record) => {
                                for (name, requirement) in record {
                                    if !self.merge_native_requirement(
                                        &mut fields,
                                        name,
                                        requirement,
                                        type_expr.span,
                                    ) {
                                        return Type::Error;
                                    }
                                }
                            }
                            _ => all_records = false,
                        }
                    }
                }
                if all_records {
                    let record = Type::Record(fields);
                    if readonly {
                        Type::readonly(record)
                    } else {
                        record
                    }
                } else {
                    let mut members = resolved.into_iter();
                    let Some(mut intersection) = members.next() else {
                        return Type::Record(Vec::new());
                    };
                    intersection = self.native_intersection_root(intersection);
                    let mut remaining = TYPE_STRUCTURE_BUDGET;
                    for member in members {
                        let member = self.native_intersection_root(member);
                        intersection = match self.intersect_native_requirement(
                            &intersection,
                            &member,
                            &mut remaining,
                            0,
                        ) {
                            Ok(intersection) => intersection,
                            Err(NativeIntersectionError::Complexity) => {
                                return self.report_type_expansion_error(type_expr.span);
                            }
                            Err(NativeIntersectionError::Disjoint) => {
                                let mut expression =
                                    crate::parser::ast::type_expr_to_string(type_expr);
                                if expression.len() > 240 {
                                    let mut end = 240;
                                    while !expression.is_char_boundary(end) {
                                        end -= 1;
                                    }
                                    expression.truncate(end);
                                    expression.push_str("...");
                                }
                                self.emit_error(
                                    format!("cannot combine native intersection requirements `{expression}`"),
                                    type_expr.span,
                                    ErrorCode::TypeMismatch,
                                    "requirements must preserve compatible fields and nominal identities",
                                );
                                return Type::Error;
                            }
                        };
                    }
                    intersection
                }
            }
            TypeExprKind::StringLiteral(value) => Type::StringLiteral(value.clone()),
            TypeExprKind::TypeOf(name) => {
                let root = name.split('.').next().unwrap_or(name);
                self.unused.used_names.insert(root.to_string());

                // Bindings aren't registered yet during the first pass — defer to second pass
                if self.registering_types {
                    return Type::Unknown;
                }

                if let Some(ty) = self.env.lookup(name) {
                    ty.clone()
                } else {
                    self.emit_error_with_help(
                        format!("cannot use `typeof` on undefined binding `{name}`"),
                        type_expr.span,
                        ErrorCode::UndefinedName,
                        "not defined",
                        "typeof can only be used with value bindings (const, fn)",
                    );
                    Type::Error
                }
            }
        }
    }

    fn merge_native_requirement(
        &mut self,
        fields: &mut Vec<(String, Type)>,
        name: String,
        requirement: Type,
        span: Span,
    ) -> bool {
        if let Some((_, previous)) = fields.iter_mut().find(|(field, _)| field == &name) {
            let mut remaining = TYPE_STRUCTURE_BUDGET;
            let merged = match self.intersect_native_requirement(
                previous,
                &requirement,
                &mut remaining,
                0,
            ) {
                Ok(merged) => merged,
                Err(NativeIntersectionError::Complexity) => {
                    self.report_type_expansion_error(span);
                    return false;
                }
                Err(NativeIntersectionError::Disjoint) => {
                    self.emit_error(
                        format!("contradictory intersection requirements for field `{name}`"),
                        span,
                        ErrorCode::TypeMismatch,
                        "use Override for deliberate field replacement",
                    );
                    return false;
                }
            };
            *previous = merged;
        } else {
            fields.push((name, requirement));
        }
        true
    }

    fn native_intersection_root(&self, ty: Type) -> Type {
        if let Some(inner) = ty.readonly_inner() {
            return Type::readonly(self.native_intersection_root(inner.clone()));
        }
        if let Type::Named(name) | Type::Applied { name, .. } = &ty
            && self.env.lookup_type(name).is_some_and(|info| {
                !info.opaque && !info.attrs.brand && matches!(info.def, super::TypeDef::Record(_))
            })
        {
            return self.env.resolve_to_concrete(&ty);
        }
        match ty {
            Type::TsUnion(members) => Type::TsUnion(
                members
                    .into_iter()
                    .map(|member| self.native_intersection_root(member))
                    .collect(),
            ),
            _ => ty,
        }
    }

    fn is_abstract_alias_parameter(&self, ty: &Type) -> bool {
        matches!(ty, Type::Named(name)
            if self.alias_template_parameters.contains(name)
                && self.active_type_params.values().any(|parameter| parameter == ty))
    }

    fn intersect_native_requirement(
        &self,
        left: &Type,
        right: &Type,
        remaining: &mut usize,
        depth: usize,
    ) -> Result<Type, NativeIntersectionError> {
        if *remaining == 0 || depth >= TYPE_STRUCTURE_DEPTH {
            return Err(NativeIntersectionError::Complexity);
        }
        *remaining -= 1;
        if matches!(left, Type::Never) || matches!(right, Type::Never) {
            return Err(NativeIntersectionError::Disjoint);
        }
        if left == right {
            return Ok(left.clone());
        }
        // A template can constrain a free parameter without proving that all
        // substitutions satisfy it. Recheck the meet at each application.
        if self.is_abstract_alias_parameter(left) {
            return Ok(right.clone());
        }
        if self.is_abstract_alias_parameter(right) {
            return Ok(left.clone());
        }
        if let Some(unfolded) = self.unfold_structural_alias(left) {
            return self.intersect_native_requirement(&unfolded, right, remaining, depth + 1);
        }
        if let Some(unfolded) = self.unfold_structural_alias(right) {
            return self.intersect_native_requirement(left, &unfolded, remaining, depth + 1);
        }
        if left.readonly_field_inner().is_some() || right.readonly_field_inner().is_some() {
            return self
                .intersect_native_requirement(
                    left.readonly_field_inner().unwrap_or(left),
                    right.readonly_field_inner().unwrap_or(right),
                    remaining,
                    depth + 1,
                )
                .map(Type::readonly_field);
        }
        if left.readonly_inner().is_some() || right.readonly_inner().is_some() {
            return self
                .intersect_native_requirement(
                    left.readonly_inner().unwrap_or(left),
                    right.readonly_inner().unwrap_or(right),
                    remaining,
                    depth + 1,
                )
                .map(Type::readonly);
        }
        if let (Some(left), Some(right)) = (left.option_inner(), right.option_inner()) {
            return match self.intersect_native_requirement(left, right, remaining, depth + 1) {
                Ok(payload) => Ok(Type::option_of(payload)),
                Err(NativeIntersectionError::Disjoint) => Ok(Type::option_of(Type::Never)),
                Err(error) => Err(error),
            };
        }
        if let Some(payload) = left.option_inner() {
            return self.intersect_native_requirement(payload, right, remaining, depth + 1);
        }
        if let Some(payload) = right.option_inner() {
            return self.intersect_native_requirement(left, payload, remaining, depth + 1);
        }
        if let (Type::Record(left), Type::Record(right)) = (left, right) {
            let mut fields = left.clone();
            for (name, requirement) in right {
                if let Some((_, previous)) = fields.iter_mut().find(|(field, _)| field == name) {
                    *previous = self.intersect_native_requirement(
                        previous,
                        requirement,
                        remaining,
                        depth + 1,
                    )?;
                } else {
                    fields.push((name.clone(), requirement.clone()));
                }
            }
            return Ok(Type::Record(fields));
        }
        if let Type::TsUnion(members) = left {
            let mut intersection = Vec::new();
            for member in members {
                match self.intersect_native_requirement(member, right, remaining, depth + 1) {
                    Ok(member) if !intersection.contains(&member) => intersection.push(member),
                    Ok(_) | Err(NativeIntersectionError::Disjoint) => {}
                    Err(error) => return Err(error),
                }
            }
            return match intersection.len() {
                0 => Err(NativeIntersectionError::Disjoint),
                1 => Ok(intersection.pop().expect("one intersection member")),
                _ => Ok(Type::TsUnion(intersection)),
            };
        }
        if matches!(right, Type::TsUnion(_)) {
            return self.intersect_native_requirement(right, left, remaining, depth + 1);
        }
        if self.record_types_compatible(left, right) {
            Ok(right.clone())
        } else if self.record_types_compatible(right, left) {
            Ok(left.clone())
        } else {
            Err(NativeIntersectionError::Disjoint)
        }
    }

    fn resolve_named_expression(
        &mut self,
        name: &str,
        type_args: &[TypeExpr],
        bounds: &[String],
        span: Span,
    ) -> Type {
        if matches!(name, "true" | "false") {
            return Type::BoolLiteral(name == "true");
        }
        if name.starts_with(|c: char| c.is_ascii_digit() || c == '-') {
            return Type::NumberLiteral(name.replace('_', ""));
        }
        if matches!(name, "Readonly" | "__ReadonlyField") {
            self.check_type_arg_arity(name, 1, type_args.len(), span);
            let inner = type_args
                .first()
                .map(|arg| self.resolve_type(arg))
                .unwrap_or(Type::Unknown);
            return if name == "Readonly" {
                Type::readonly(inner)
            } else {
                Type::readonly_field(inner)
            };
        }
        if let Some(owner) = name.strip_suffix(".Mutation") {
            return self.derived_patch_type(owner, type_args, span);
        }
        if let Some(owner) = name.strip_suffix(".Changes") {
            return self.derived_changes_type(owner, type_args, span);
        }
        if matches!(name, "Mutation" | "Changes")
            && let Some(TypeExpr {
                kind:
                    TypeExprKind::Named {
                        name: owner,
                        type_args: args,
                        ..
                    },
                ..
            }) = type_args.first()
        {
            return if name == "Mutation" {
                self.derived_patch_type(owner, args, span)
            } else {
                self.derived_changes_type(owner, args, span)
            };
        }
        if name == "Change" {
            let value = type_args
                .first()
                .map(|arg| self.resolve_type(arg))
                .unwrap_or(Type::Unknown);
            return Type::Record(vec![
                ("before".into(), value.clone()),
                ("after".into(), value),
            ]);
        }
        if name == "FieldMutation" {
            let value = type_args
                .first()
                .map(|arg| self.resolve_type(arg))
                .unwrap_or(Type::Unknown);
            return Type::TsUnion(vec![
                Type::Record(vec![
                    ("tag".into(), Type::StringLiteral("Assign".into())),
                    ("value".into(), value),
                ]),
                Type::Record(vec![("tag".into(), Type::StringLiteral("Clear".into()))]),
                Type::Record(vec![(
                    "tag".into(),
                    Type::StringLiteral("Unchanged".into()),
                )]),
            ]);
        }
        if matches!(name, "StandardSchema.Input" | "StandardSchema.Output") {
            let [target] = type_args else {
                self.emit_error(
                    format!("{name} expects one schema type"),
                    span,
                    ErrorCode::TypeMismatch,
                    "use typeof schema",
                );
                return Type::Error;
            };
            let ty = self.resolve_type(target);
            return self.schema_projection(
                &ty,
                if name == "StandardSchema.Input" {
                    "input"
                } else {
                    "output"
                },
            );
        }
        if name == "__Indexed" {
            return self.resolve_union_utility(name, type_args, span);
        }
        if name == "OneOf" {
            return Type::TsUnion(type_args.iter().map(|arg| self.resolve_type(arg)).collect());
        }
        if matches!(
            name,
            "ElementOf" | "KeyOf" | "ValueOf" | "Exclude" | "Extract" | "Override"
        ) {
            return self.resolve_union_utility(name, type_args, span);
        }
        if name == "NoInfer"
            && let [inner] = type_args
        {
            return self.resolve_type(inner);
        }
        // Store bounds information for later trait bound checking
        if !bounds.is_empty() {
            self.env.define_type_param_bounds(name, bounds.to_vec());
        }
        self.resolve_named_type(name, type_args, span)
    }

    // Representation inspection deliberately includes opaque aliases, without
    // making their underlying types available to ordinary assignability.
    fn erased_collision(
        &self,
        ty: &Type,
        null: bool,
        active: &mut Vec<Type>,
        remaining: &mut usize,
    ) -> bool {
        let Some(next) = remaining.checked_sub(1) else {
            return true;
        };
        *remaining = next;
        if active.len() >= TYPE_STRUCTURE_DEPTH {
            return true;
        }
        if let Some(inner) = ty.readonly_inner().or_else(|| ty.readonly_field_inner()) {
            return self.erased_collision(inner, null, active, remaining);
        }
        match ty {
            Type::Null => null,
            Type::Unit | Type::Undefined | Type::Settable(_) => !null,
            Type::Unknown => true,
            Type::Var(var) => match type_var::snapshot(var) {
                type_var::TypeVar::Link { type_ } => {
                    self.erased_collision(&type_, null, active, remaining)
                }
                type_var::TypeVar::Generic { id } => {
                    if active.contains(ty) {
                        return true;
                    }
                    active.push(ty.clone());
                    let collision = self.generic_constraints.get(&id).is_none_or(|bounds| {
                        bounds
                            .iter()
                            .all(|bound| self.erased_collision(bound, null, active, remaining))
                    });
                    active.pop();
                    collision
                }
                type_var::TypeVar::Unbound { .. } => true,
            },
            Type::Named(name) | Type::Applied { name, .. } => {
                // A free template parameter is not an unknown value: only the
                // actual substitution and its bounds determine erasure safety.
                if self.is_abstract_alias_parameter(ty) {
                    return false;
                }
                let Some(info) = self.env.lookup_type(name) else {
                    return self.env.get_type_param_bounds(name).is_some();
                };
                let super::TypeDef::Alias(alias) = &info.def else {
                    return false;
                };
                if active.contains(ty) {
                    return false;
                }
                let resolved = self.env.resolve_type_expression(alias);
                let resolved = if let Type::Applied { args, .. } = ty {
                    let substitutions = info
                        .type_params
                        .iter()
                        .cloned()
                        .zip(args.iter().cloned())
                        .collect();
                    if !charge_substituted_type_structure(&resolved, remaining, &substitutions, 0) {
                        return true;
                    }
                    type_var::substitute_params(&resolved, &info.type_params, args)
                } else {
                    resolved
                };
                active.push(ty.clone());
                let collision = self.erased_collision(&resolved, null, active, remaining);
                active.pop();
                collision
            }
            Type::Opaque { base, .. } => self.erased_collision(base, null, active, remaining),
            Type::TsUnion(types) => types
                .iter()
                .any(|ty| self.erased_collision(ty, null, active, remaining)),
            _ if ty.is_option() => {
                !null
                    || ty
                        .option_inner()
                        .is_some_and(|inner| self.erased_collision(inner, null, active, remaining))
            }
            _ => false,
        }
    }

    fn may_be_absent(&self, ty: &Type) -> bool {
        let mut remaining = TYPE_STRUCTURE_BUDGET;
        self.erased_collision(ty, false, &mut Vec::new(), &mut remaining)
    }

    pub(super) fn check_erased_payload(&mut self, name: &str, inner: &Type, span: Span) {
        let null_collision = name == type_layout::TYPE_SETTABLE && self.may_be_null(inner);
        if !self.registering_types && (self.may_be_absent(inner) || null_collision) {
            if inner.is_generic_var() && name == type_layout::TYPE_OPTION {
                self.emit_error_with_help(
                    format!("`{name}<{inner}>` cannot distinguish a present value from absence"),
                    span,
                    ErrorCode::TypeMismatch,
                    "the parameter's constraints do not exclude undefined, the representation of None",
                    "use a tagged enum for generic values, e.g. enum Maybe<T> { Present(T), Missing }, or store a record in Option",
                );
                return;
            }
            self.emit_error(
                format!("`{name}<{inner}>` cannot distinguish a present value from absence"),
                span,
                ErrorCode::TypeMismatch,
                "wrap the payload in a distinct record or variant",
            );
        }
    }

    fn may_be_null(&self, ty: &Type) -> bool {
        let mut remaining = TYPE_STRUCTURE_BUDGET;
        self.erased_collision(ty, true, &mut Vec::new(), &mut remaining)
    }

    pub(super) fn check_applied_erased_payloads(&mut self, ty: &Type, span: Span) {
        if !self.registering_types {
            let mut remaining = TYPE_STRUCTURE_BUDGET;
            self.check_specialized_erased_payloads(ty, span, &mut Vec::new(), &mut remaining);
        }
    }

    // Reachability depends on declaration syntax, not on recursively growing
    // applications. A nominal back-edge with no erased fields needs no
    // specialization at all.
    fn type_def_reaches_erased_payload(
        &self,
        name: &str,
        active: &mut Vec<String>,
        remaining: &mut usize,
    ) -> bool {
        if active.iter().any(|entry| entry == name) {
            return false;
        }
        if active.len() >= TYPE_STRUCTURE_DEPTH || *remaining == 0 {
            return true;
        }
        let Some(info) = self.env.lookup_type(name) else {
            return false;
        };
        *remaining -= 1;
        active.push(name.to_owned());
        let mut reaches = |expression: &TypeExpr| {
            self.type_expr_reaches_erased_payload(expression, active, remaining)
        };
        let reachable = match &info.def {
            super::TypeDef::Alias(alias) => reaches(alias),
            super::TypeDef::Record(entries) => entries
                .iter()
                .filter_map(|entry| entry.as_field())
                .any(|field| reaches(&field.type_ann)),
            super::TypeDef::Union(variants) => variants
                .iter()
                .flat_map(|variant| &variant.fields)
                .any(|field| reaches(&field.type_ann)),
            super::TypeDef::StringLiteralUnion(_) => false,
        };
        active.pop();
        reachable
    }

    fn type_expr_reaches_erased_payload(
        &self,
        expression: &TypeExpr,
        active: &mut Vec<String>,
        remaining: &mut usize,
    ) -> bool {
        let Some(next) = remaining.checked_sub(1) else {
            return true;
        };
        *remaining = next;
        match &expression.kind {
            TypeExprKind::Named {
                name, type_args, ..
            } => {
                matches!(
                    name.as_str(),
                    type_layout::TYPE_OPTION | type_layout::TYPE_SETTABLE
                ) || type_args.iter().any(|argument| {
                    self.type_expr_reaches_erased_payload(argument, active, remaining)
                }) || self.type_def_reaches_erased_payload(name, active, remaining)
            }
            TypeExprKind::Record(fields) => fields.iter().any(|field| {
                self.type_expr_reaches_erased_payload(&field.type_ann, active, remaining)
            }),
            TypeExprKind::Function {
                params,
                return_type,
                ..
            } => {
                params.iter().any(|parameter| {
                    self.type_expr_reaches_erased_payload(&parameter.type_ann, active, remaining)
                }) || self.type_expr_reaches_erased_payload(return_type, active, remaining)
            }
            TypeExprKind::Array(inner) => {
                self.type_expr_reaches_erased_payload(inner, active, remaining)
            }
            TypeExprKind::Tuple(items) | TypeExprKind::Intersection(items) => items
                .iter()
                .any(|item| self.type_expr_reaches_erased_payload(item, active, remaining)),
            TypeExprKind::TypeOf(_) => true,
            TypeExprKind::StringLiteral(_) => false,
        }
    }

    fn check_named_erased_payloads(
        &mut self,
        name: &str,
        ty: &Type,
        span: Span,
        active: &mut Vec<ErasedApplication>,
        remaining: &mut usize,
    ) {
        if let Type::Applied { args, .. } = ty {
            for arg in args.iter() {
                self.check_specialized_erased_payloads(arg, span, active, remaining);
            }
        }
        let Some(info) = self.env.lookup_type(name).cloned() else {
            return;
        };
        let mut reachability_budget = TYPE_STRUCTURE_BUDGET;
        if !self.type_def_reaches_erased_payload(name, &mut Vec::new(), &mut reachability_budget) {
            return;
        }
        let application = ErasedApplication {
            name: name.to_owned(),
            arguments: match ty {
                Type::Applied { args, .. } => args
                    .iter()
                    .map(|arg| (self.may_be_absent(arg), self.may_be_null(arg)))
                    .collect(),
                _ => Vec::new(),
            },
        };
        if active.contains(&application) {
            return;
        }
        active.push(application);
        let mut check = |expression: &TypeExpr| {
            let resolved = self.env.resolve_type_expression(expression);
            let resolved = if let Type::Applied { args, .. } = ty {
                let substitutions = info
                    .type_params
                    .iter()
                    .cloned()
                    .zip(args.iter().cloned())
                    .collect();
                if !charge_substituted_type_structure(&resolved, remaining, &substitutions, 0) {
                    self.type_expansion_error(span);
                    return;
                }
                type_var::substitute_params(&resolved, &info.type_params, args)
            } else {
                resolved
            };
            self.check_specialized_erased_payloads(&resolved, span, active, remaining);
        };
        match &info.def {
            super::TypeDef::Alias(alias) => check(alias),
            super::TypeDef::Record(entries) => {
                for field in entries.iter().filter_map(|entry| entry.as_field()) {
                    check(&field.type_ann);
                }
            }
            super::TypeDef::Union(variants) => {
                for field in variants.iter().flat_map(|variant| &variant.fields) {
                    check(&field.type_ann);
                }
            }
            super::TypeDef::StringLiteralUnion(_) => {}
        }
        active.pop();
    }

    fn check_specialized_erased_payloads(
        &mut self,
        ty: &Type,
        span: Span,
        active: &mut Vec<ErasedApplication>,
        remaining: &mut usize,
    ) {
        let Some(next) = remaining.checked_sub(1) else {
            self.type_expansion_error(span);
            return;
        };
        *remaining = next;
        if active.len() >= TYPE_STRUCTURE_DEPTH {
            self.type_expansion_error(span);
            return;
        }
        if ty.is_option()
            && let Some(inner) = ty.option_inner()
        {
            self.check_erased_payload(type_layout::TYPE_OPTION, inner, span);
        }
        match ty {
            Type::Named(name) | Type::Applied { name, .. } => {
                self.check_named_erased_payloads(name, ty, span, active, remaining);
            }
            Type::Settable(inner) => {
                self.check_erased_payload(type_layout::TYPE_SETTABLE, inner, span);
                self.check_specialized_erased_payloads(inner, span, active, remaining);
            }
            Type::Array(inner) | Type::Promise(inner) | Type::Opaque { base: inner, .. } => {
                self.check_specialized_erased_payloads(inner, span, active, remaining);
            }
            Type::Tuple(types) | Type::TsUnion(types) => {
                for ty in types {
                    self.check_specialized_erased_payloads(ty, span, active, remaining);
                }
            }
            Type::Record(fields) => {
                for (_, ty) in fields {
                    self.check_specialized_erased_payloads(ty, span, active, remaining);
                }
            }
            Type::Union { variants, .. } => {
                for ty in variants.iter().flat_map(|(_, fields)| fields) {
                    self.check_specialized_erased_payloads(ty, span, active, remaining);
                }
            }
            Type::Function {
                params,
                return_type,
                ..
            } => {
                for ty in params {
                    self.check_specialized_erased_payloads(ty, span, active, remaining);
                }
                self.check_specialized_erased_payloads(return_type, span, active, remaining);
            }
            Type::Set { element } => {
                self.check_specialized_erased_payloads(element, span, active, remaining);
            }
            Type::Map { key, value } | Type::RecordMap { key, value } => {
                self.check_specialized_erased_payloads(key, span, active, remaining);
                self.check_specialized_erased_payloads(value, span, active, remaining);
            }
            _ => {}
        }
    }

    pub(super) fn check_type_arg_arity(
        &mut self,
        name: &str,
        expected: usize,
        actual: usize,
        span: Span,
    ) {
        // Skip when no type args are provided — bare `Option`, `Result`, etc. are
        // valid (inner types default to Unknown and may be inferred later).
        if actual == expected || actual == 0 {
            return;
        }
        // A stdlib type such as `URL` takes no arguments at all, so it needs
        // its own wording. "expects 0 type argument(s)" reads as a bug.
        let (message, help) = if expected == 0 {
            (
                format!("`{name}` takes no type arguments, found {actual}"),
                format!("`{name}` is not a generic type"),
            )
        } else {
            (
                format!("`{name}` expects {expected} type argument(s), found {actual}"),
                format!("`{name}` takes exactly {expected} type argument(s)"),
            )
        };

        self.emit_error_with_help(
            message,
            span,
            ErrorCode::TypeArgumentArity,
            "wrong number of type arguments",
            help,
        );
    }

    fn should_expand_named_type(&self, name: &str, info: &super::TypeInfo) -> bool {
        if self.registering_types
            || self.expanding_types.iter().any(|active| active == name)
            || (info.attrs.brand && !crate::record_resolution::is_scoped_alias(&info.def))
            || (info.opaque && !crate::record_resolution::is_scoped_alias(&info.def))
            // Sensitive field metadata belongs to the declaration, not its
            // structural expansion. Keep that identity for presentation while
            // compatibility still resolves the ordinary structural shape.
            || self.sensitive_type(&Type::Named(name.to_owned()))
        {
            return false;
        }
        if !info.type_params.is_empty() {
            return true;
        }
        if let super::TypeDef::Alias(alias) = &info.def {
            // An imported foreign alias can be known only through chain probes.
            // Its producer's unresolved target is not a consumer type name.
            if self.is_imported_name(name)
                && let super::TypeExprKind::Named { name: target, .. } = &alias.kind
                && !type_layout::is_builtin_type(target)
                && !type_layout::is_tangi_native_utility_type(target)
                && self.env.lookup_type(target).is_none()
                && self.env.lookup(target).is_none()
            {
                return false;
            }
            // Private aliases must expand before leaving producer scope.
            // Locally, keep the name of a nested record for field navigation.
            return self.signature_scope == super::SignatureScope::Imported
                || self.expanding_types.is_empty()
                || !matches!(alias.kind, super::TypeExprKind::Record(_));
        }
        // Generic records have an existing structural input contract. Expand
        // their nested records once, retaining scoped back-edges. An alias
        // alone is not a structural-record context: its nominal field types
        // must remain nominal, including inside arrays and promises.
        let generic_record_context = self.expanding_types.iter().any(|active| {
            self.env.lookup_type(active).is_some_and(|info| {
                !info.type_params.is_empty() && matches!(info.def, super::TypeDef::Record(_))
            })
        });
        !self.nominal_import_types.contains(name)
            && (!name.contains("::") || generic_record_context)
            && (generic_record_context || self.shadowed_import_types.contains(name))
    }

    fn mark_type_used(&mut self, name: &str) {
        let root = name.split('.').next().unwrap_or(name);
        self.unused.used_names.insert(root.to_string());
        if !name.contains("::") {
            return;
        }
        for module in self.resolved_imports.values() {
            for declaration in &module.type_decls {
                if matches!(&declaration.def,
                    super::TypeDef::Alias(TypeExpr {
                        kind: TypeExprKind::Named { name: owner, .. }, ..
                    }) if owner == name)
                {
                    self.unused.used_names.insert(declaration.name.clone());
                }
            }
        }
    }

    fn utility_literal_keys(&self, expr: &TypeExpr) -> Option<Vec<String>> {
        match &expr.kind {
            TypeExprKind::StringLiteral(key) => Some(vec![key.clone()]),
            TypeExprKind::Named {
                name, type_args, ..
            } if name == "OneOf" => {
                let mut keys = Vec::new();
                for arg in type_args {
                    keys.extend(self.utility_literal_keys(arg)?);
                }
                Some(keys)
            }
            TypeExprKind::Named {
                name, type_args, ..
            } if type_args.is_empty() => match self.active_type_params.get(name)? {
                Type::StringLiteral(key) => Some(vec![key.clone()]),
                Type::Foreign { name, .. } if name.starts_with('"') && name.ends_with('"') => {
                    Some(vec![name[1..name.len() - 1].to_owned()])
                }
                _ => None,
            },
            _ => None,
        }
    }

    fn unconstrained_utility_key(&self, expr: &TypeExpr) -> bool {
        match &expr.kind {
            TypeExprKind::Named {
                name, type_args, ..
            } => match name.as_str() {
                "OneOf" => type_args
                    .iter()
                    .any(|arg| self.unconstrained_utility_key(arg)),
                "Array" => true,
                // A named type may itself constrain its parameters (e.g. Extract).
                // Leave these expressions to TypeScript rather than rejecting K
                // just because it occurs somewhere inside a type argument.
                _ => {
                    self.active_type_params.contains_key(name)
                        && self.utility_literal_keys(expr).is_none()
                }
            },
            TypeExprKind::Tuple(_)
            | TypeExprKind::Array(_)
            | TypeExprKind::Record(_)
            | TypeExprKind::Function { .. } => true,
            TypeExprKind::StringLiteral(_)
            | TypeExprKind::TypeOf(_)
            | TypeExprKind::Intersection(_) => false,
        }
    }

    fn resolve_record_utility(&mut self, name: &str, args: &[TypeExpr], span: Span) -> Type {
        let arity = if matches!(name, "Pick" | "Omit") {
            2
        } else {
            1
        };
        self.check_type_arg_arity(name, arity, args.len(), span);
        let resolved: Vec<_> = args.iter().map(|arg| self.resolve_type(arg)).collect();
        if arity == 2
            && let Some(key) = args.get(1)
            && self.unconstrained_utility_key(key)
        {
            self.emit_error(
                format!(
                    "{name} requires concrete keys; unconstrained generic keys are unsupported"
                ),
                key.span,
                ErrorCode::TypeMismatch,
                "use literal keys or OneOf of literal keys",
            );
            return Type::Error;
        }
        let Some(target) = resolved.first() else {
            return Type::Error;
        };
        let concrete = self.resolve_named_to_concrete(target);
        // Readonly changes write permissions, not dictionary key/value types.
        // Like structural records below, retain those types for read-only
        // stdlib operations and their callback adapters.
        if name == "Readonly"
            && matches!(concrete.as_ref().unwrap_or(target), Type::RecordMap { .. })
        {
            return concrete.as_ref().unwrap_or(target).clone();
        }
        let Type::Record(fields) = concrete.as_ref().unwrap_or(target) else {
            if name == "Pick" && self.type_contains_active_param(target) {
                self.emit_error(
                    "Pick requires a concrete record source; unconstrained generic sources are unsupported",
                    span,
                    ErrorCode::TypeMismatch,
                    "apply Pick to the imported record before passing it to a generic alias",
                );
                return Type::Error;
            }
            // Opaque TypeScript types still need TypeScript's evaluator.
            return Type::Named(name.to_owned());
        };
        let keys = if arity == 2 {
            let Some(key_expr) = args.get(1) else {
                return Type::Error;
            };
            let Some(keys) = self.utility_literal_keys(key_expr) else {
                return Type::Named(name.to_owned());
            };
            if name == "Pick" {
                for key in &keys {
                    if !fields.iter().any(|(field, _)| field == key) {
                        self.emit_error(
                            format!("type has no field `{key}`"),
                            args[1].span,
                            ErrorCode::TypeMismatch,
                            "Pick keys must name existing fields",
                        );
                        return Type::Error;
                    }
                }
            }
            keys
        } else {
            Vec::new()
        };
        Type::Record(
            fields
                .iter()
                .filter(|(field, _)| match name {
                    "Pick" => keys.contains(field),
                    "Omit" => !keys.contains(field),
                    _ => true,
                })
                .map(|(field, ty)| {
                    let ty = match name {
                        "Partial" if !ty.is_option() && !ty.is_settable() => {
                            Type::option_of(ty.clone())
                        }
                        // Boundary types do not distinguish nullable payloads from
                        // optional properties. Never erase a required null value.
                        // This also applies to Required<T>.
                        _ => ty.clone(),
                    };
                    (field.clone(), ty)
                })
                .collect(),
        )
    }

    fn resolve_ts_utility(&mut self, name: &str, args: &[TypeExpr], span: Span) -> Type {
        match name {
            "Partial" | "Required" | "Readonly" | "Pick" | "Omit" => {
                self.resolve_record_utility(name, args, span)
            }
            _ => {
                for arg in args {
                    self.resolve_type(arg);
                }
                Type::Named(name.to_string())
            }
        }
    }

    fn resolve_union_utility(&mut self, name: &str, args: &[TypeExpr], span: Span) -> Type {
        let arity = if matches!(name, "Exclude" | "Extract" | "Override" | "__Indexed") {
            2
        } else {
            1
        };
        if args.len() != arity {
            self.check_type_arg_arity(name, arity, args.len(), span);
            return Type::Error;
        }
        let resolved = self.resolve_type(&args[0]);
        let target = self.env.resolve_to_concrete(&resolved);
        let target = if let Some(inner) = target.readonly_inner() {
            inner.clone()
        } else {
            target
        };
        if name == "__Indexed" {
            let index = self.resolve_type(&args[1]);
            if super::type_var::any_nested(&target, &|ty| matches!(ty, Type::Var(_)))
                || super::type_var::any_nested(&index, &|ty| matches!(ty, Type::Var(_)))
            {
                return Type::Applied {
                    name: "__Indexed".into(),
                    args: vec![target, index].into(),
                };
            }
        }
        let union = |members: Vec<Type>| {
            let mut unique = Vec::new();
            for member in members {
                if !matches!(member, Type::Never) && !unique.contains(&member) {
                    unique.push(member);
                }
            }
            match unique.len() {
                0 => Type::Never,
                1 => unique.remove(0),
                _ => Type::TsUnion(unique),
            }
        };
        self.resolve_structural_utility(name, target, args, span, union)
    }

    fn resolve_structural_utility(
        &mut self,
        name: &str,
        target: Type,
        args: &[TypeExpr],
        span: Span,
        union: fn(Vec<Type>) -> Type,
    ) -> Type {
        let target = target.readonly_inner().cloned().unwrap_or(target);
        match (name, target) {
            ("__Indexed", Type::TsUnion(members)) => {
                let values = members
                    .into_iter()
                    .map(|member| self.resolve_structural_utility(name, member, args, span, union))
                    .collect();
                union(values)
            }
            ("__Indexed", Type::Record(fields)) => {
                let index = self.resolve_type(&args[1]);
                let keys = match index {
                    Type::TsUnion(keys) => keys,
                    key => vec![key],
                };
                let mut values = Vec::new();
                for key in keys {
                    if let Type::StringLiteral(key) = key
                        && let Some((_, value)) = fields.iter().find(|(name, _)| *name == key)
                    {
                        values.push(value.clone());
                    } else {
                        self.emit_error(
                            "indexed type key is not present in the record",
                            span,
                            ErrorCode::TypeMismatch,
                            "use a literal key from KeyOf",
                        );
                        return Type::Error;
                    }
                }
                union(values)
            }
            ("__Indexed", Type::RecordMap { key, value }) => {
                let index = self.resolve_type(&args[1]);
                if self.types_compatible(&key, &index) {
                    (*value).clone()
                } else {
                    self.emit_error(
                        "indexed type key does not match the record key",
                        span,
                        ErrorCode::TypeMismatch,
                        "use a compatible key",
                    );
                    Type::Error
                }
            }
            ("__Indexed", Type::Array(inner)) => {
                let index = self.resolve_type(&args[1]);
                if matches!(index, Type::Number | Type::NumberLiteral(_)) {
                    (*inner).clone()
                } else {
                    self.emit_error(
                        "array type lookup requires number",
                        span,
                        ErrorCode::TypeMismatch,
                        "use number as the index type",
                    );
                    Type::Error
                }
            }
            ("__Indexed", Type::Tuple(parts)) => match self.resolve_type(&args[1]) {
                Type::Number => union(parts),
                Type::NumberLiteral(index) => {
                    if let Some(value) = index
                        .parse::<usize>()
                        .ok()
                        .and_then(|index| parts.get(index))
                    {
                        value.clone()
                    } else {
                        self.emit_error(
                            "tuple type index is out of bounds",
                            span,
                            ErrorCode::TypeMismatch,
                            "use a valid tuple index",
                        );
                        Type::Error
                    }
                }
                _ => {
                    self.emit_error(
                        "tuple type lookup requires a numeric index",
                        span,
                        ErrorCode::TypeMismatch,
                        "use a numeric literal or number",
                    );
                    Type::Error
                }
            },
            (_, target) => self.resolve_nonindexed_utility(name, target, args, span, union),
        }
    }

    fn resolve_nonindexed_utility(
        &mut self,
        name: &str,
        target: Type,
        args: &[TypeExpr],
        span: Span,
        union: fn(Vec<Type>) -> Type,
    ) -> Type {
        match (name, target) {
            ("ElementOf", Type::Array(inner)) => (*inner).clone(),
            ("ElementOf", Type::Tuple(parts)) => union(parts),
            ("KeyOf", Type::Record(fields)) => union(
                fields
                    .into_iter()
                    .map(|(key, _)| Type::StringLiteral(key))
                    .collect(),
            ),
            ("ValueOf", Type::Record(fields)) => {
                union(fields.into_iter().map(|(_, value)| value).collect())
            }
            ("KeyOf", Type::RecordMap { key, .. }) => (*key).clone(),
            ("ValueOf", Type::RecordMap { value, .. }) => (*value).clone(),
            ("Exclude" | "Extract", target) => {
                let filter = self.resolve_type(&args[1]);
                let members = match target {
                    Type::TsUnion(members) => members,
                    other => vec![other],
                };
                union(
                    members
                        .into_iter()
                        .filter(|member| {
                            (!matches!(filter, Type::Never)
                                && self.types_compatible(&filter, member))
                                == (name == "Extract")
                        })
                        .collect(),
                )
            }
            ("Override", Type::Record(mut fields)) => {
                let resolved = self.resolve_type(&args[1]);
                let replacement = self.env.resolve_to_concrete(&resolved);
                if let Type::Record(replacements) = replacement {
                    for (key, value) in replacements {
                        if let Some((_, previous)) =
                            fields.iter_mut().find(|(name, _)| *name == key)
                        {
                            *previous = value;
                        } else {
                            fields.push((key, value));
                        }
                    }
                    Type::Record(fields)
                } else {
                    self.emit_error(
                        "Override requires record operands",
                        span,
                        ErrorCode::TypeMismatch,
                        "use a record type",
                    );
                    Type::Error
                }
            }
            _ => {
                self.emit_error(
                    format!("invalid operand for {name}"),
                    span,
                    ErrorCode::TypeMismatch,
                    "use a supported structural type",
                );
                Type::Error
            }
        }
    }

    fn resolve_input_type(
        &mut self,
        name: &str,
        owner: &str,
        type_args: &[TypeExpr],
        span: Span,
    ) -> Type {
        self.mark_type_used(owner);
        let Some(info) = self.env.lookup_type(owner).cloned() else {
            self.emit_error(
                format!("unknown input type `{name}`"),
                span,
                ErrorCode::UndefinedName,
                "unknown record",
            );
            return Type::Error;
        };
        if info.opaque {
            self.emit_error(
                format!("opaque type `{owner}` has no public Input"),
                span,
                ErrorCode::TypeMismatch,
                "use an explicit factory",
            );
            return Type::Error;
        }
        let Some(_) = crate::record_resolution::fields(owner, |name| {
            self.env
                .lookup_type(name)
                .filter(|info| !info.opaque)
                .map(|info| (info.type_params.clone(), info.def.clone()))
        }) else {
            self.emit_error(
                format!("`{owner}` is not a record"),
                span,
                ErrorCode::TypeMismatch,
                "Input requires a record",
            );
            return Type::Error;
        };
        self.check_type_arg_arity(owner, info.type_params.len(), type_args.len(), span);
        let args = type_args
            .iter()
            .map(|arg| self.resolve_type(arg))
            .collect::<Vec<_>>();
        Type::Applied {
            name: name.to_owned(),
            args: args.into(),
        }
    }

    fn active_type_argument(&mut self, name: &str, span: Span) -> Option<Type> {
        let generic = self.active_type_params.get(name)?;
        let Some(remaining) = self.type_resolution_budget.as_mut() else {
            return Some(Type::Error);
        };
        if !charge_type_structure(generic, remaining) {
            return Some(self.type_expansion_error(span));
        }
        Some(generic.clone())
    }

    #[allow(clippy::too_many_lines)]
    pub(crate) fn resolve_named_type(
        &mut self,
        name: &str,
        type_args: &[TypeExpr],
        span: Span,
    ) -> Type {
        self.mark_type_used(name);
        if let Some(owner) = name.strip_suffix(".Input") {
            return self.resolve_input_type(name, owner, type_args, span);
        }

        // A user-declared generic type parameter (`T`, `U`, …) resolves to
        // its hydrated `Generic` variable — each occurrence of the same name
        // inside the signature gets the same Generic, so inference sees them
        // as tied together.
        if type_args.is_empty()
            && let Some(generic) = self.active_type_argument(name, span)
        {
            return generic;
        }
        if let Some(info) = self.env.lookup_type(name)
            && !info.type_params.is_empty()
            && (matches!(info.def, super::TypeDef::Union(_))
                || (matches!(info.def, super::TypeDef::Record(_))
                    && !matches!(self.env.lookup(name), Some(Type::Foreign { .. }))))
        {
            self.check_type_arg_arity(name, info.type_params.len(), type_args.len(), span);
            let applied = Type::Applied {
                name: name.to_string(),
                args: type_args.iter().map(|arg| self.resolve_type(arg)).collect(),
            };
            self.check_applied_erased_payloads(&applied, span);
            return applied;
        }
        if name == type_layout::TYPE_SECRET && self.env.lookup_type(name).is_none() {
            self.check_type_arg_arity(name, 1, type_args.len(), span);
            return Type::Applied {
                name: name.into(),
                args: type_args.iter().map(|arg| self.resolve_type(arg)).collect(),
            };
        }
        if self.env.lookup_type(name).is_none()
            && let Some(builtin) = super::types::BuiltinGeneric::named(name)
        {
            self.check_type_arg_arity(name, builtin.arity(), type_args.len(), span);
            return builtin.resolve(|index| {
                let inner = type_args
                    .get(index)
                    .map(|arg| self.resolve_type(arg))
                    .unwrap_or(Type::Unknown);
                if index == 0
                    && !type_args.is_empty()
                    && matches!(name, type_layout::TYPE_OPTION | type_layout::TYPE_SETTABLE)
                {
                    self.check_erased_payload(name, &inner, span);
                }
                inner
            });
        }

        match name {
            type_layout::TYPE_NUMBER => Type::Number,
            type_layout::TYPE_STRING => Type::String,
            type_layout::TYPE_BOOLEAN => Type::Bool,
            "bigint" | "symbol" => {
                self.check_type_arg_arity(name, 0, type_args.len(), span);
                Type::Named(name.to_string())
            }
            type_layout::TYPE_UNIT => Type::Unit,
            type_layout::TYPE_UNDEFINED => Type::Undefined,
            "null" => Type::Null,
            "never" => Type::Never,
            type_layout::TYPE_UNKNOWN => Type::Unknown,
            type_layout::TYPE_ERROR | type_layout::TYPE_RESPONSE => Type::Named(name.to_string()),
            _ => {
                // Trait names are not types — always error when used in a type position.
                if !self.registering_types && self.traits.trait_defs.contains_key(name) {
                    self.emit_error_with_help(
                        format!("`{name}` is a trait, not a type — traits cannot be used in type positions"),
                        span,
                        ErrorCode::TraitUsedAsType,
                        "trait, not a type",
                        "traits are compile-time contracts and cannot appear as types",
                    );
                    return Type::Error;
                }

                // Check if this is a known user-defined type or imported name.
                // Skip validation during type registration (forward references).
                // If the env has a Foreign type, preserve it — and encode any
                // concrete type arguments into the name so `Router<Bindings>`
                // doesn't collapse to `Router` (which would make `Router<A>`
                // and `Router<B>` indistinguishable). Encoding is skipped when
                // any argument is a generic type parameter because Type::Generic
                // isn't substituted through Foreign name strings: baking "E"
                // into a Foreign name would leak the unresolved placeholder
                // past instantiation sites.
                if matches!(self.env.lookup(name), Some(Type::Foreign { .. }))
                    && !self.env.lookup_type(name).is_some_and(|info| {
                        matches!(info.def, super::TypeDef::Union(_))
                            || crate::record_resolution::is_scoped_alias(&info.def)
                    })
                {
                    self.resolve_foreign_type_application(name, type_args)
                } else if let Some(info) = self.env.lookup_type(name)
                    && !info.opaque
                    && let super::TypeDef::StringLiteralUnion(values) = &info.def
                {
                    let union =
                        Type::TsUnion(values.iter().cloned().map(Type::StringLiteral).collect());
                    self.check_type_arg_arity(name, 0, type_args.len(), span);
                    union
                } else if let Some(info) = self.env.lookup_type(name)
                    // Capture nested structural fields while specializing in the
                    // declaration's scope, before a consumer can shadow their names.
                    && self.should_expand_named_type(name, info)
                {
                    if self.signature_scope != super::SignatureScope::Imported
                        && type_args.is_empty()
                        && info.type_params.is_empty()
                        && let super::TypeDef::Alias(alias) = &info.def
                        && !self.env.type_expr_depends_on_value(alias)
                        && let Some(result) = self.env.checked_type_alias(name)
                    {
                        let Some(remaining) = self.type_resolution_budget.as_mut() else {
                            return Type::Error;
                        };
                        if !charge_type_structure(result, remaining) {
                            return self.type_expansion_error(span);
                        }
                        return result.clone();
                    }
                    // Catalogs may contain many columns, but a projected key
                    // costs only the resulting literals at each subsequent use.
                    let projection = type_args.is_empty()
                        && info.type_params.is_empty()
                        && matches!(&info.def, super::TypeDef::Alias(TypeExpr {
                            kind: TypeExprKind::Named { name, .. }, ..
                        }) if name == "__Indexed");
                    if projection && let Some(result) = self.literal_projections.get(name) {
                        let Some(remaining) = self.type_resolution_budget.as_mut() else {
                            return Type::Error;
                        };
                        if !charge_type_structure(result, remaining) {
                            return self.type_expansion_error(span);
                        }
                        return result.clone();
                    }
                    let info = info.clone();
                    self.check_type_arg_arity(name, info.type_params.len(), type_args.len(), span);
                    let args: Vec<_> = type_args.iter().map(|arg| self.resolve_type(arg)).collect();
                    let result = self.specialize_type_definition(name, info, args);
                    if projection
                        && matches!(&result, Type::TsUnion(parts) if parts.iter().all(|part| matches!(part, Type::StringLiteral(_))))
                    {
                        self.literal_projections
                            .insert(name.to_owned(), result.clone());
                    }
                    result
                } else if let Some(info) = self.env.lookup_type(name)
                    && !self.registering_types
                    && type_args.is_empty()
                    && info.type_params.is_empty()
                    && !info.opaque
                    && !info.attrs.brand
                    && matches!(info.def, super::TypeDef::Alias(_))
                    && !self.expanding_types.iter().any(|active| active == name)
                    && !self.env.has_checked_alias(name)
                {
                    // Keep the nested name for navigation, but prepare its
                    // semantic projection while all producer declarations are
                    // available. The context-free resolver cannot evaluate
                    // utilities inside a captured record's fields.
                    let info = info.clone();
                    self.specialize_type_definition(name, info, Vec::new());
                    Type::Named(name.to_owned())
                } else if !type_args.is_empty()
                    && let Some(info) = self.env.lookup_type(name)
                    && (info.opaque
                        || info.attrs.brand
                        || self.sensitive_type(&Type::Named(name.to_owned())))
                    && matches!(info.def, super::TypeDef::Alias(_))
                {
                    let expected = info.type_params.len();
                    self.check_type_arg_arity(name, expected, type_args.len(), span);
                    let applied = Type::Applied {
                        name: name.to_string(),
                        args: type_args.iter().map(|arg| self.resolve_type(arg)).collect(),
                    };
                    self.check_applied_erased_payloads(&applied, span);
                    applied
                } else if type_layout::is_ts_utility_type(name)
                    && self.env.lookup_type(name).is_none()
                {
                    self.resolve_ts_utility(name, type_args, span)
                } else if self.registering_types || self.env.lookup_type(name).is_some() {
                    Type::Named(name.to_string())
                } else if name.contains('.') {
                    self.resolve_dotted_type(name, span)
                } else if let Some(ty) = self.resolve_value_type_name(name, span) {
                    ty
                } else if self.ambient_types.contains_key(name)
                    && !type_layout::is_ts_utility_type(name)
                {
                    // Accept ambient type names from TypeScript lib definitions
                    // (e.g., Date, RegExp, URL, HTMLElement) as valid type annotations.
                    Type::Named(name.to_string())
                } else if self.stdlib.declares_type(name) && !self.is_imported_name(name) {
                    // A type the stdlib itself declares, such as `URL`.
                    // TypeScript cannot teach the resolver these names when
                    // the project tsconfig omits the lib that holds them, so
                    // the stdlib registry answers instead.
                    //
                    // Everything the user wrote is checked first. A value
                    // binding of the same name reaches the branch above and
                    // keeps its error, and an import keeps its own type, which
                    // is what the `is_imported_name` guard covers for a name
                    // that never reached the env. `register_ambient_types`
                    // leaves the name unbound, so an ambient constructor value
                    // does not shadow the type.
                    self.check_type_arg_arity(name, 0, type_args.len(), span);
                    // Resolve the arguments even though the type takes none.
                    // The walk marks every name inside them used, and reports
                    // a name that does not resolve.
                    for arg in type_args {
                        self.resolve_type(arg);
                    }
                    Type::Named(name.to_string())
                } else {
                    self.emit_error_with_help(
                        format!("unknown type `{name}`"),
                        span,
                        ErrorCode::UndefinedName,
                        "not defined",
                        "check the spelling or import/define this type",
                    );
                    Type::Error
                }
            }
        }
    }

    fn resolve_value_type_name(&mut self, name: &str, span: Span) -> Option<Type> {
        let ty = self.env.lookup(name)?;
        // Accept values as type names if they represent type-like values:
        // unions (variant constructors), records (imported TS objects),
        // or named types. Reject arbitrary values like component functions.
        Some(if matches!(ty, Type::Error) {
            Type::Error
        } else if matches!(ty, Type::Union { .. } | Type::Record(_) | Type::Named(_)) {
            Type::Named(name.to_string())
        } else if self.is_imported_name(name) && self.dts_generic_params.contains_key(name) {
            ty.clone()
        } else if matches!(ty, Type::Function { .. } | Type::TsUnion(_))
            && self.is_imported_name(name)
        {
            // Imported function and union aliases are valid type names.
            // Keep the import-only guard: local runtime values are not types.
            ty.clone()
        } else {
            self.emit_error_with_help(
                format!("`{name}` is a value, not a type"),
                span,
                ErrorCode::UndefinedName,
                "cannot use a value as a type",
                "check the spelling or import/define this type",
            );
            Type::Error
        })
    }

    fn resolve_foreign_type_application(&mut self, name: &str, type_args: &[TypeExpr]) -> Type {
        let mut resolved_args: Vec<Type> = type_args.iter().map(|t| self.resolve_type(t)).collect();
        // Defaults form a contiguous tail, as in TypeScript.
        self.pad_with_dts_defaults(name, &mut resolved_args);
        if resolved_args.is_empty() {
            Type::foreign(name.to_string())
        } else if resolved_args
            .iter()
            .any(|t| self.type_contains_active_param(t))
        {
            Type::foreign_application(name.to_string(), resolved_args)
        } else {
            let args_str: Vec<String> = resolved_args.iter().map(|t| t.to_string()).collect();
            Type::foreign_application(format!("{}<{}>", name, args_str.join(", ")), resolved_args)
        }
    }

    /// Resolve a dotted type name such as `JSX.Element` or `Intl.DateTimeFormat`.
    ///
    /// Tangi does not model TypeScript namespaces yet (#848), so the resolver
    /// cannot walk a dotted name segment by segment. It classifies the name
    /// against what the loaders recorded, and reports E002 unless a loader
    /// declared the whole name. See `classify_dotted_type`.
    fn resolve_dotted_type(&mut self, name: &str, span: Span) -> Type {
        let help = match self.classify_dotted_type(name) {
            DottedType::Declared | DottedType::Unlisted => return Type::Named(name.to_string()),
            DottedType::UnknownMember { namespace, member } => format!(
                "`{namespace}` declares no type `{member}`; check the spelling, or the namespace this type comes from"
            ),
            DottedType::UnknownRoot { root } => format!(
                "`{root}` is not an imported name and not an ambient namespace, so check the spelling, or import the namespace this type comes from"
            ),
        };

        self.emit_error_with_help(
            format!("unknown type `{name}`"),
            span,
            ErrorCode::UndefinedName,
            "not defined",
            help,
        );

        Type::Error
    }

    /// Classify a dotted type name against the namespaces the loaders
    /// described.
    ///
    /// A loader records a namespace member twice: under its bare name, and
    /// under its qualified name. So a name the tables carry is declared, and
    /// a name they do not carry is a bad member of a namespace they do
    /// describe. A namespace that no loader described at all leaves the
    /// member unchecked, because there is no member list to test it against.
    ///
    /// `JSX` is unchecked on purpose. See the arm that names it.
    ///
    /// The first segment is deliberately not looked up as a value, as a Tangi
    /// type, or as an ambient interface. None of the three has members, so
    /// `Option.Option.Aaa` and `Element.Anything` are both typos, and neither
    /// must resolve.
    fn classify_dotted_type<'a>(&self, name: &'a str) -> DottedType<'a> {
        if self.ambient_types.contains_key(name)
            || type_layout::is_builtin_type(name)
            || self.dts_imports_declare(name)
        {
            return DottedType::Declared;
        }

        let root = name.split('.').next().unwrap_or(name);

        // `JSX` is unchecked, and this arm is deliberate. Tangi holds one
        // hardcoded name for the namespace it owns, `JSX.Element` in
        // `type_layout`, and one name is not a member list. `JSX` is
        // therefore a namespace whose contents Tangi cannot describe, so the
        // member stays unchecked, the same as an imported root that no
        // loader listed.
        //
        // TypeScript does describe it. An emitted component names React's
        // `JSX` namespace, so `JSX.IntrinsicElements` type checks there. A
        // checker that rejected the name would disagree with the code it
        // emits, which is worse than not checking it. #1544 gives `JSX` a
        // real member list, and this arm moves to the member check then.
        if type_layout::is_builtin_namespace(root) {
            return DottedType::Unlisted;
        }

        // An ambient namespace always carries its member list, because one
        // walk records the namespace and its members together.
        if let Some(namespace) = self.ambient_namespace_prefix(name) {
            return DottedType::unknown_member(name, namespace);
        }

        if self.imported_root_names.contains(root) {
            if self.dts_imports_list_members_of(root) {
                return DottedType::unknown_member(name, root);
            }

            return DottedType::Unlisted;
        }

        DottedType::UnknownRoot { root }
    }

    /// True when an imported module declares `name` as a namespace member.
    fn dts_imports_declare(&self, name: &str) -> bool {
        self.dts_imports
            .values()
            .any(|exports| exports.iter().any(|export| export.name == name))
    }

    /// True when an imported module lists any member of the namespace
    /// `root`, so a member of `root` that is absent is a typo rather than a
    /// name the loader never saw.
    fn dts_imports_list_members_of(&self, root: &str) -> bool {
        let prefix = format!("{root}.");

        self.dts_imports.values().any(|exports| {
            exports
                .iter()
                .any(|export| export.name.starts_with(&prefix))
        })
    }

    /// The longest dotted prefix of `name` that is an ambient namespace.
    ///
    /// The ambient loader records a nested namespace under its qualified
    /// name, so `@types/react` contributes `React` and `React.JSX`. This
    /// tests the longest prefix first, so `React.JSX.Element` matches the
    /// entry `React.JSX` rather than the bare root `React`.
    fn ambient_namespace_prefix<'a>(&self, name: &'a str) -> Option<&'a str> {
        let mut prefix_ends: Vec<usize> = name.match_indices('.').map(|(at, _)| at).collect();

        while let Some(end) = prefix_ends.pop() {
            if self.ambient_namespaces.contains(&name[..end]) {
                return Some(&name[..end]);
            }
        }

        None
    }

    /// True if `ty` contains anywhere in its tree an unresolved type-parameter
    /// marker: a fresh inference `Var`, or a `Named` whose name is a currently-
    /// active user-written generic (e.g. `E` inside `Context<{ Bindings: E }>`).
    /// Nested params must trigger the same bare-Foreign fallback as top-level
    /// ones — otherwise the placeholder leaks into the encoded Foreign name
    /// string and the Foreign-vs-Foreign compat check rejects legitimate
    /// instantiations.
    fn type_contains_active_param(&self, ty: &Type) -> bool {
        type_var::any_nested(ty, &|t: &Type| match t {
            Type::Var(_) => true,
            Type::Named(n) => self.active_type_params.contains_key(n.as_str()),
            _ => false,
        })
    }

    /// Pad `args` with .d.ts-declared default type parameters for generic
    /// `name`, so a user-written `Foo<A>` materializes as `Foo<A, DefB>`
    /// when the declaration reads `Foo<A, B = DefB>`. Padding stops at the
    /// first param with no default; TypeScript requires defaults to form a
    /// contiguous tail, and we mirror that.
    fn pad_with_dts_defaults(&self, name: &str, args: &mut Vec<Type>) {
        pad_foreign_args_with_defaults(&self.dts_generic_params, name, args);
    }
}

/// Module-level helper so `wrap_boundary_type` callers can apply the same
/// padding without going through a `Checker` method. `args` is mutated in
/// place — padding stops at the first parameter with no default.
pub(crate) fn pad_foreign_args_with_defaults(
    registry: &std::collections::HashMap<String, Vec<crate::interop::GenericParamInfo>>,
    name: &str,
    args: &mut Vec<Type>,
) {
    let Some(param_infos) = registry.get(name) else {
        return;
    };
    if args.len() >= param_infos.len() {
        return;
    }
    for info in &param_infos[args.len()..] {
        let Some(default_ts) = &info.default else {
            break;
        };
        args.push(crate::interop::wrap_boundary_type(default_ts));
    }
}

/// How a dotted type name stands against the namespaces the interop loaders
/// described.
enum DottedType<'a> {
    /// A loader recorded the whole name, so the name is a type.
    Declared,
    /// A loader described the namespace, and the namespace holds no such
    /// type.
    UnknownMember { namespace: &'a str, member: &'a str },
    /// The first segment names something real, and no loader listed what
    /// that thing holds. The member stays unchecked.
    Unlisted,
    /// Nothing knows the first segment.
    UnknownRoot { root: &'a str },
}

impl<'a> DottedType<'a> {
    /// Build the unknown-member answer for `name` under `namespace`.
    ///
    /// `namespace` is a prefix of `name`, so the member is the rest of the
    /// name after the dot that follows the prefix.
    fn unknown_member(name: &'a str, namespace: &'a str) -> Self {
        DottedType::UnknownMember {
            namespace,
            member: &name[namespace.len() + 1..],
        }
    }
}
