use serde_json::json;

use crate::interop::{FunctionParam, ObjectField, TsType};

use super::ForeignType;

pub(super) fn require_fixed_tuple_length(is_literal: bool) -> Result<(), String> {
    if is_literal {
        Ok(())
    } else {
        Err(
            "optional or variadic TypeScript tuple; expose a fixed tuple or array from a typed TypeScript wrapper"
                .into(),
        )
    }
}

/// Both callers have already proved an actual TSRS array/tuple identity.
pub(super) fn readonly_sequence(native: tsrs_core::P<tsrs_checker::Type>) -> bool {
    if native.is_tuple_type() {
        native
            .target()
            .unwrap_or(native)
            .as_tuple_type()
            .is_readonly()
    } else {
        native
            .symbol()
            .is_some_and(|symbol| symbol.name() == "ReadonlyArray")
    }
}

// The protocol flags are from the pinned TSRS TypeFlags, not JS compiler enums.
// A query that only selects a property never walks the owner's other members.
impl<'a> ForeignType<'a> {
    pub(crate) fn project(&self) -> Result<TsType, String> {
        self.materialize(&mut Vec::new(), &mut 128, &[])
    }

    pub(crate) fn project_declaration(&self) -> Result<Option<TsType>, String> {
        let snapshot = self.snapshot;
        let data = snapshot
            .session
            .snapshot_data(snapshot.id)
            .map_err(|error| error.to_string())?;
        let project = tsrs_project::Handle(snapshot.project);
        let native = data
            .checker_state
            .registry
            .resolve_type(
                project,
                u32::try_from(self.id).map_err(|error| error.to_string())?,
                None,
            )
            .map_err(|error| error.to_string())?;
        let program = data
            .get_program(project)
            .map_err(|error| error.to_string())?;
        // Registry handles belong to the API checker. Another lease can have
        // different built-in type identities, even within the same program.
        use tsrs_core::context::{CheckerLifetime, Context, with_checker_lifetime};
        let context = with_checker_lifetime(&Context::background(), CheckerLifetime::API);
        let mut checker = program.get_type_checker(&context);
        use tsrs_ast::SymbolFlags;
        let is_map = ["Map", "ReadonlyMap"].into_iter().any(|name| {
            native.symbol().is_some()
                && native.symbol()
                    == checker.get_global_symbol_exported(name, SymbolFlags::Type, None)
        });
        if !is_map && checker.get_index_infos_of_type_exported(native).is_empty() {
            return Ok(None);
        }
        super::exports::View::global(&mut checker)
            .project_checked(native)
            .map(Some)
    }

    pub(crate) fn project_preserving(&self, names: &[&str]) -> Result<TsType, String> {
        self.materialize(&mut Vec::new(), &mut 128, names)
    }

    pub(crate) fn validate_record_input(&self) -> Result<(), String> {
        if self.flags == u64::from(tsrs_checker::TypeFlags::Union.bits()) {
            for member in self.members()? {
                member.validate_record_input()?;
            }
            return Ok(());
        }
        let data = self
            .snapshot
            .session
            .snapshot_data(self.snapshot.id)
            .map_err(|e| e.to_string())?;
        let project = tsrs_project::Handle(self.snapshot.project);
        let native = data
            .checker_state
            .registry
            .resolve_type(
                project,
                u32::try_from(self.id).map_err(|e| e.to_string())?,
                None,
            )
            .map_err(|e| e.to_string())?;
        let program = data.get_program(project).map_err(|e| e.to_string())?;
        use tsrs_core::context::{CheckerLifetime, Context, with_checker_lifetime};
        let context = with_checker_lifetime(&Context::background(), CheckerLifetime::API);
        let mut checker = program.get_type_checker(&context);
        let indexes = checker.get_index_infos_of_type_exported(native);
        if !indexes.is_empty()
            && !(indexes.len() == 1
                && indexes[0].key_type().flags() == tsrs_checker::TypeFlags::String
                && checker.get_properties_of_type_exported(native).is_empty())
        {
            return Err("Record operations require a pure string index signature; numeric or mixed indexed objects retain their foreign contract".into());
        }
        Ok(())
    }

    /// Keep globally resolved native instances nominal, not reconstructed records.
    pub(crate) fn standard_reference(&self) -> Result<Option<TsType>, String> {
        self.native_reference(&[])
    }

    pub(crate) fn standard_reference_preserving(
        &self,
        names: &[&str],
    ) -> Result<Option<TsType>, String> {
        let Some(reference) = self.standard_reference()? else {
            return Ok(None);
        };
        // The global reference establishes Promise identity, but its payload
        // still needs the caller's nominal Tangi identity, proven by TSRS.
        if !names.is_empty()
            && matches!(&reference, TsType::Generic { name, .. } if name == "Promise")
        {
            let awaited = self
                .snapshot
                .query("getAwaitedType", json!({"type": self.id}))?;
            if !awaited.is_null() && awaited["id"] != self.id {
                return Ok(Some(TsType::Generic {
                    name: "Promise".into(),
                    args: vec![self.snapshot.foreign(&awaited)?.project_preserving(names)?],
                }));
            }
        }
        Ok(Some(reference))
    }

    fn native_reference(&self, names: &[&str]) -> Result<Option<TsType>, String> {
        use tsrs_ast::SymbolFlags;
        use tsrs_checker::{ObjectFlags, TypeFlags};
        use tsrs_core::context::{CheckerLifetime, Context, with_checker_lifetime};

        if self.flags != u64::from(TypeFlags::Object.bits()) {
            return Ok(None);
        }
        let snapshot = self.snapshot;
        let data = snapshot
            .session
            .snapshot_data(snapshot.id)
            .map_err(|e| e.to_string())?;
        let project = tsrs_project::Handle(snapshot.project);
        let native = data
            .checker_state
            .registry
            .resolve_type(
                project,
                u32::try_from(self.id).map_err(|e| e.to_string())?,
                None,
            )
            .map_err(|e| e.to_string())?;
        let Some(symbol) = native.symbol() else {
            return Ok(None);
        };
        if names.is_empty()
            && (!symbol
                .flags()
                .intersects(SymbolFlags::Interface | SymbolFlags::Class)
                || matches!(
                    symbol.name(),
                    "Object" | "Function" | "Array" | "ReadonlyArray"
                ))
        {
            return Ok(None);
        }
        if !names.is_empty() && !names.contains(&symbol.name()) {
            return Ok(None);
        }
        let program = data.get_program(project).map_err(|e| e.to_string())?;
        let context = with_checker_lifetime(&Context::background(), CheckerLifetime::API);
        let mut checker = program.get_type_checker(&context);
        if names.is_empty()
            && !matches!(symbol.name(), "Map" | "Promise")
            && native.object_flags().intersects(ObjectFlags::Reference)
            && !checker.get_type_arguments_exported(native).is_empty()
        {
            return Ok(None);
        }
        if native.symbol()
            != checker.get_global_symbol_exported(symbol.name(), SymbolFlags::Type, None)
        {
            return Ok(None);
        }
        let projected = super::exports::View::global(&mut checker).project(native, 1);
        if symbol.name() != "Map" {
            return Ok(Some(projected));
        }
        Ok(matches!(projected, TsType::StandardMap { .. }).then_some(projected))
    }

    fn sequence_is_readonly(&self) -> Result<bool, String> {
        let data = self
            .snapshot
            .session
            .snapshot_data(self.snapshot.id)
            .map_err(|e| e.to_string())?;
        let native = data
            .checker_state
            .registry
            .resolve_type(
                tsrs_project::Handle(self.snapshot.project),
                u32::try_from(self.id).map_err(|e| e.to_string())?,
                None,
            )
            .map_err(|e| e.to_string())?;
        Ok(readonly_sequence(native))
    }

    pub(crate) fn can_select_fields(&self) -> bool {
        !self.tuple && matches!(self.flags, 1_048_576 | 268_435_456)
    }

    pub(crate) fn can_select_result_fields(&self) -> Result<bool, String> {
        // Ask TS for common properties of object unions without expanding
        // unrelated payloads. A nullable union must still become an Option.
        if self.flags == 134_217_728 {
            return Ok(self.members()?.iter().all(Self::can_select_fields));
        }
        Ok(self.can_select_fields())
    }

    // Only the selected wire representation needs conversion. In particular,
    // a number supplied to `number | Options` never needs Options' callbacks.
    pub(super) fn project_input(
        &self,
        expr: &crate::parser::ast::Expr,
        optional: &mut bool,
        result_error: Option<&ForeignType<'_>>,
    ) -> Result<TsType, String> {
        if matches!(self.flags, 1 | 2) {
            return Ok(TsType::Unknown);
        }
        // Adapt only an actual Result, not a structural argument accepted by
        // the same TypeScript union. Expression syntax cannot establish this.
        if let Some(error) = result_error
            && self.flags == 134_217_728
            && let Some(result) = self.project_result_input(error)?
        {
            return Ok(result);
        }
        // Iterator methods live on the prototype. Rebuilding the input as a
        // record to omit optional keys loses that prototype and its receiver.
        if let Some(iterator) = self.native_reference(&[
            "AsyncIterator",
            "Iterator",
            "IterableIterator",
            "AsyncIterableIterator",
        ])? {
            return Ok(iterator);
        }
        self.project_literal(expr, optional)
    }

    fn project_array_literal(
        &self,
        elements: &[crate::parser::ast::Expr],
    ) -> Result<TsType, String> {
        use crate::parser::ast::ExprKind;
        let mut projected = match self.project()? {
            // A fresh mutable literal can satisfy a readonly tuple formal.
            // Keep its positional context without turning the source readonly.
            TsType::Generic { name, mut args } if name == "Readonly" => args.remove(0),
            projected => projected,
        };
        if let TsType::Tuple(parts) = &mut projected {
            for (part, element) in parts.iter_mut().zip(elements) {
                if matches!(part, TsType::StringLiteral(_))
                    && matches!(element.kind, ExprKind::String(_))
                {
                    *part = TsType::Primitive("string".into());
                }
            }
        }
        Ok(projected)
    }

    fn project_callback_union(
        &self,
        expr: &crate::parser::ast::Expr,
        optional: &mut bool,
    ) -> Result<Option<TsType>, String> {
        let mut callable = None;
        for member in self.members()? {
            let signatures = self
                .snapshot
                .query("getSignaturesOfType", json!({"type":member.id,"kind":0}))?;
            if signatures
                .as_array()
                .is_some_and(|signatures| !signatures.is_empty())
            {
                if callable.is_some() {
                    return Ok(None);
                }
                callable = Some(member);
            }
        }
        callable
            .map(|callable| {
                *optional = false;
                callable.project_literal(expr, optional)
            })
            .transpose()
    }

    fn project_callback(&self, arity: usize) -> Result<TsType, String> {
        let signatures = self
            .snapshot
            .query("getSignaturesOfType", json!({"type":self.id,"kind":0}))?;
        let Some([signature]) = signatures.as_array().map(Vec::as_slice) else {
            return self.project();
        };
        let symbols = self.snapshot.query(
            "getParametersOfSignature",
            json!({"objectId":signature["id"]}),
        )?;
        let declared = symbols
            .as_array()
            .ok_or("TSRS: missing callback parameters")?;
        let rest = declared
            .last()
            .map(|symbol| self.snapshot.parameter_modifiers(symbol))
            .transpose()?
            .flatten()
            .is_some_and(|(_, rest)| rest);
        if arity > declared.len() && !rest {
            return self.project();
        }
        let mut inputs = Vec::with_capacity(arity);
        for index in 0..arity {
            let symbol = &declared[index.min(declared.len() - 1)];
            let Some((optional, is_rest)) = self.snapshot.parameter_modifiers(symbol)? else {
                return self.project();
            };
            let mut ty = self.snapshot.symbol_type(&symbol["reference"])?.project()?;
            if is_rest {
                let TsType::Array(element) = ty else {
                    return self.project();
                };
                ty = *element;
            }
            inputs.push(FunctionParam {
                ty,
                optional: optional && !is_rest,
            });
        }
        let returned = self.snapshot.query(
            "getReturnTypeOfSignature",
            json!({"objectId":signature["id"]}),
        )?;
        Ok(TsType::Function {
            params: inputs,
            return_type: Box::new(self.snapshot.foreign(&returned)?.project()?),
        })
    }

    fn string_index_type(&self) -> Result<Option<TsType>, String> {
        use tsrs_checker::TypeFlags;
        let snapshot = self.snapshot;
        let data = snapshot
            .session
            .snapshot_data(snapshot.id)
            .map_err(|e| e.to_string())?;
        let project = tsrs_project::Handle(snapshot.project);
        let native = data
            .checker_state
            .registry
            .resolve_type(
                project,
                u32::try_from(self.id).map_err(|e| e.to_string())?,
                None,
            )
            .map_err(|e| e.to_string())?;
        let program = data.get_program(project).map_err(|e| e.to_string())?;
        let mut checker = program.get_type_checker(&Default::default());
        let indexes = checker.get_index_infos_of_type_exported(native);
        Ok(indexes
            .iter()
            .find(|index| index.key_type().flags() == TypeFlags::String)
            .map(|index| super::exports::View::global(&mut checker).project(index.value_type(), 0)))
    }

    fn project_object_literal(
        &self,
        fields: &[(String, crate::parser::ast::Expr)],
    ) -> Result<Option<TsType>, String> {
        let mut selected = Vec::with_capacity(fields.len());
        let mut index = None;
        for (name, value) in fields {
            let (ty, optional) = if let Some((ty, mut optional)) = self.lookup_property(name)? {
                (ty.project_literal(value, &mut optional)?, optional)
            } else {
                if index.is_none() {
                    index = self.string_index_type()?;
                }
                let Some(ty) = &index else { return Ok(None) };
                (ty.clone(), false)
            };
            selected.push(ObjectField {
                name: name.clone(),
                ty,
                optional,
            });
        }
        Ok(Some(TsType::Object(selected)))
    }

    fn project_object_union(
        &self,
        fields: &[(String, crate::parser::ast::Expr)],
    ) -> Result<Option<TsType>, String> {
        let mut parts = Vec::new();
        for member in self.members()? {
            if member.can_select_fields()
                && let Some(part) = member.project_object_literal(fields)?
            {
                parts.push(part);
            }
        }
        Ok(match parts.len() {
            0 => None,
            1 => Some(parts.remove(0)),
            _ => Some(TsType::Union(parts)),
        })
    }

    fn project_literal(
        &self,
        expr: &crate::parser::ast::Expr,
        optional: &mut bool,
    ) -> Result<TsType, String> {
        use crate::parser::ast::ExprKind;
        if let ExprKind::Grouped(inner) = &expr.kind {
            return self.project_literal(inner, optional);
        }
        if let ExprKind::Unary {
            op: crate::parser::ast::UnaryOp::Readonly,
            operand,
        } = &expr.kind
        {
            // TSRS has accepted this fresh literal in the selected call.
            // Its instantiated formal can be mutable; retain the explicit
            // Tangi argument view instead of rechecking away its readonlyness.
            let projected = self.project_literal(operand, optional)?;
            return Ok(match projected {
                TsType::Generic { ref name, .. }
                    if matches!(name.as_str(), "Readonly" | "ReadonlyArray") =>
                {
                    projected
                }
                projected => TsType::Generic {
                    name: "Readonly".into(),
                    args: vec![projected],
                },
            });
        }
        // A supplied arrow selects the callable arm of an optional callback
        // or a callback/sentinel union. Project that arm using the declared
        // inputs below, rather than expanding unused library context inputs.
        if matches!(expr.kind, ExprKind::Arrow { .. })
            && self.flags == 134_217_728
            && let Some(projected) = self.project_callback_union(expr, optional)?
        {
            return Ok(projected);
        }
        // TS checks literal arguments against the selected declaration. Tangi
        // assigns the expression itself a widened string type, unlike results.
        if self.flags == 1024 && matches!(expr.kind, ExprKind::String(_)) {
            return Ok(TsType::Primitive("string".into()));
        }
        if self.flags == 2048 && matches!(expr.kind, ExprKind::Number(_)) {
            return Ok(TsType::Primitive("number".into()));
        }
        if self.flags == 134_217_728
            && let ExprKind::Object(fields) = &expr.kind
            && fields
                .iter()
                .all(|(_, value)| !matches!(value.kind, ExprKind::Spread(_)))
            && let Some(projected) = self.project_object_union(fields)?
        {
            *optional = false;
            return Ok(projected);
        }
        if self.flags == 134_217_728 {
            let flag = match expr.kind {
                ExprKind::Number(_) => Some(64),
                ExprKind::String(_) => Some(32),
                ExprKind::Bool(_) => Some(256),
                _ => None,
            };
            if let Some(flag) = flag
                && let Some(part) = self.members()?.iter().find(|t| t.flags == flag)
            {
                *optional = false;
                return part.project();
            }
        }
        if let ExprKind::Array(elements) = &expr.kind
            && self.tuple
        {
            return self.project_array_literal(elements);
        }
        // A callback may ignore trailing library context parameters. They never
        // cross the boundary, and expanding them can pull in the entire SDK.
        // Keep all declared inputs and the resolved return contract.
        if let ExprKind::Arrow { params, .. } = &expr.kind
            && self.can_select_fields()
        {
            return self.project_callback(params.len());
        }
        if let ExprKind::Object(fields) = &expr.kind
            && fields
                .iter()
                .all(|(_, value)| !matches!(value.kind, ExprKind::Spread(_)))
            && self.can_select_fields()
        {
            if let Some(projected) = self.project_object_literal(fields)? {
                *optional = false;
                return Ok(projected);
            }
            return self.project();
        }
        let mut ty = self.project()?;
        // A supplied object literal cannot be omitted. Adapt only its own
        // keys, not inherited members of the generic constraint.
        if let ExprKind::Object(fields) = &expr.kind {
            if *optional {
                *optional = false;
                if let TsType::Union(parts) = &mut ty {
                    parts.retain(|p| !matches!(p, TsType::Undefined));
                    if parts.len() == 1 {
                        ty = parts.remove(0);
                    }
                }
            }
            if let TsType::Object(formals) = &mut ty
                && fields
                    .iter()
                    .all(|(_, value)| !matches!(value.kind, ExprKind::Spread(_)))
            {
                formals.retain(|p| fields.iter().any(|(key, _)| key == &p.name));
            }
        }
        Ok(ty)
    }

    pub(super) fn result_error(&self) -> Result<Option<ForeignType<'a>>, String> {
        Ok(self.result_input_shape()?.and_then(|(_, error)| error))
    }

    fn result_input_shape(
        &self,
    ) -> Result<Option<(ForeignType<'a>, Option<ForeignType<'a>>)>, String> {
        if self.flags != 134_217_728 {
            return Ok(None);
        }
        let members = self.members()?;
        if members.len() != 2 {
            return Ok(None);
        }
        let mut success = None;
        let mut failure = None;
        for member in members {
            let Some((tag, false)) = member.lookup_property("ok")? else {
                return Ok(None);
            };
            match tag.project()? {
                TsType::BooleanLiteral(true) if success.is_none() => {
                    let Some((payload, false)) = member.lookup_property("value")? else {
                        return Ok(None);
                    };
                    success = Some(payload);
                }
                TsType::BooleanLiteral(false) if failure.is_none() => {
                    failure = Some(match member.lookup_property("error")? {
                        Some((payload, false)) => Some(payload),
                        Some((_, true)) | None => None,
                    });
                }
                _ => return Ok(None),
            }
        }
        Ok(success.zip(failure))
    }

    fn project_result_input(
        &self,
        actual_error: &ForeignType<'_>,
    ) -> Result<Option<TsType>, String> {
        let Some((payload, _)) = self.result_input_shape()? else {
            return Ok(None);
        };
        let payload = payload.project()?;
        // TSRS validated the caller's complete Result against the formal.
        // Use its error contract for ABI emission too: the formal may name a
        // dependency-private interface structurally compatible with this input.
        // Metadata-rich caller types can retain their locally available name.
        let error = match actual_error.project() {
            Ok(projected) => projected,
            Err(reason) => actual_error.nominal_type()?.ok_or(reason)?,
        };
        Ok(Some(TsType::Union(vec![
            TsType::Object(vec![
                ObjectField {
                    name: "ok".into(),
                    ty: TsType::BooleanLiteral(true),
                    optional: false,
                },
                ObjectField {
                    name: "value".into(),
                    ty: payload,
                    optional: false,
                },
            ]),
            TsType::Object(vec![
                ObjectField {
                    name: "ok".into(),
                    ty: TsType::BooleanLiteral(false),
                    optional: false,
                },
                ObjectField {
                    name: "error".into(),
                    ty: error,
                    optional: false,
                },
            ]),
        ])))
    }

    fn callable_signature(
        &self,
        sig: &serde_json::Value,
        stack: &mut Vec<u64>,
        remaining: &mut usize,
        names: &[&str],
    ) -> Result<(Vec<FunctionParam>, TsType), String> {
        let snapshot = self.snapshot;
        let mut parameters = Vec::new();
        // Compact signature references do not carry a complete file symbol ID.
        let symbols = snapshot.query("getParametersOfSignature", json!({"objectId":sig["id"]}))?;
        for symbol in symbols.as_array().into_iter().flatten() {
            let ty = snapshot
                .symbol_type(&symbol["reference"])?
                .materialize(stack, remaining, names)?;
            let (optional, rest) = snapshot.parameter_modifiers(symbol)?.unwrap_or_default();
            parameters.push(FunctionParam {
                ty: if rest {
                    match ty {
                        TsType::Array(inner) => TsType::Rest(inner),
                        ty => ty,
                    }
                } else {
                    ty
                },
                optional,
            });
        }
        let returned = snapshot.query("getReturnTypeOfSignature", json!({"objectId":sig["id"]}))?;
        let result = snapshot
            .foreign(&returned)?
            .materialize(stack, remaining, names)?;
        Ok((parameters, result))
    }

    /// Local arguments can prevent a direct query. Only expose a callable
    /// when every applicable declaration agrees at this arity; the generated
    /// consumer check still resolves the actual call with TSRS.
    pub(crate) fn common_call(&self, arity: usize) -> Result<TsType, String> {
        let signatures = self
            .snapshot
            .query("getSignaturesOfType", json!({"type":self.id,"kind":0}))?;
        let mut common = None;
        let mut remaining = 128;
        for signature in signatures.as_array().ok_or("TSRS: missing signatures")? {
            let (mut params, result) =
                self.callable_signature(signature, &mut Vec::new(), &mut remaining, &[])?;
            if params.iter().any(|p| matches!(p.ty, TsType::Rest(_))) {
                return Err(
                    "a variadic method needs a directly typed receiver and arguments".into(),
                );
            }
            if arity > params.len() || params[arity..].iter().any(|p| !p.optional) {
                continue;
            }
            params.truncate(arity);
            // At a supplied slot, month: number and month?: number agree
            // on the present payload (lib.es5 and lib.es2017.date).
            for param in &mut params {
                if param.optional
                    && let TsType::Union(parts) = &mut param.ty
                {
                    parts.retain(|part| *part != TsType::Undefined);
                    if parts.len() == 1 {
                        param.ty = parts.remove(0);
                    }
                }
                param.optional = false;
            }
            let signature = TsType::Function {
                params,
                return_type: Box::new(result),
            };
            if common
                .as_ref()
                .is_some_and(|previous| previous != &signature)
            {
                return Err("ambiguous static method; give the arguments explicit types".into());
            }
            common = Some(signature);
        }
        common.ok_or_else(|| format!("no static method signature accepts {arity} arguments"))
    }

    fn materialize(
        &self,
        stack: &mut Vec<u64>,
        remaining: &mut usize,
        names: &[&str],
    ) -> Result<TsType, String> {
        if let Some(reference) = self.standard_reference_preserving(names)? {
            return Ok(reference);
        }
        if matches!(self.flags, 1_048_576 | 268_435_456 | 134_217_728)
            && let Some(local) = self.preserved_named_type(names)?
        {
            return Ok(local);
        }
        if *remaining == 0 || stack.len() >= 12 || stack.contains(&self.id) {
            return Err("recursive or oversized foreign type; use a typed wrapper".into());
        }
        *remaining -= 1;
        stack.push(self.id);
        let ty = match self.flags {
            4 => TsType::Undefined,
            8 => TsType::Null,
            16 => TsType::Primitive("void".into()),
            32 => TsType::Primitive("string".into()),
            64 => TsType::Primitive("number".into()),
            // Unique-symbol identity stays in the TSRS reference and connected
            // operation. The native value view must still accept symbol keys.
            512 | 16_384 => TsType::Named("symbol".into()),
            2048 => {
                let display = self
                    .snapshot
                    .query("typeToString", json!({"type":self.id,"flags":0}))?;
                let value = display
                    .as_str()
                    .and_then(|value| value.parse::<f64>().ok())
                    .ok_or("unavailable numeric literal discriminant")?;
                TsType::NumberLiteral(value)
            }
            1024 => {
                let display = self
                    .snapshot
                    .query("typeToString", json!({"type":self.id,"flags":0}))?;
                let value = display
                    .as_str()
                    .ok_or("unavailable string literal discriminant")?;
                TsType::StringLiteral(
                    serde_json::from_str(value)
                        .map_err(|_| "unavailable string literal discriminant")?,
                )
            }
            // Preserve literal tags until boundary wrapping recognizes Results.
            8192 => {
                let display = self
                    .snapshot
                    .query("typeToString", json!({"type":self.id,"flags":0}))?;
                match display.as_str() {
                    Some("true") => TsType::BooleanLiteral(true),
                    Some("false") => TsType::BooleanLiteral(false),
                    _ => return Err("unavailable boolean literal discriminant".into()),
                }
            }
            // TSRS also represents boolean as the union of true and false.
            256 | 134_217_984 => TsType::Primitive("boolean".into()),
            262_144 => TsType::Primitive("never".into()),
            524_288 => {
                let name = self
                    .snapshot
                    .query("typeToString", json!({"type":self.id,"flags":0}))?;
                TsType::TypeParameter(name.as_str().ok_or("missing type parameter name")?.into())
            }
            // TSRS exposes callable builders and their methods as intersections.
            1_048_576 | 268_435_456 => self.object(stack, remaining, names)?,
            134_217_728 => {
                let mut parts = Vec::new();
                for member in self.members()? {
                    let part = member.materialize(stack, remaining, names)?;
                    if !parts.contains(&part) {
                        parts.push(part);
                    }
                }
                // Nullable/optional booleans arrive as false | true | undefined.
                // Keep singleton literals for tags, but normalize the pair before
                // optional record fields extract their non-null payload.
                if parts.contains(&TsType::BooleanLiteral(false))
                    && parts.contains(&TsType::BooleanLiteral(true))
                {
                    parts.retain(|part| !matches!(part, TsType::BooleanLiteral(_)));
                    parts.push(TsType::Primitive("boolean".into()));
                }
                if parts.len() == 1 {
                    parts.remove(0)
                } else {
                    TsType::Union(parts)
                }
            }
            1 => TsType::Any,
            2 => TsType::Unknown,
            _ => {
                if let Some(reference) = self.preserved_named_type(&[])? {
                    stack.pop();
                    return Ok(reference);
                }
                let display = self
                    .snapshot
                    .query("typeToString", json!({"type": self.id, "flags": 0}))?;
                return Err(format!(
                    "unsupported TypeScript type `{}`; expose a concrete string, number, boolean, record or array from a typed TypeScript wrapper",
                    display.as_str().unwrap_or("<unavailable>")
                ));
            }
        };
        stack.pop();
        Ok(ty)
    }

    fn object(
        &self,
        stack: &mut Vec<u64>,
        remaining: &mut usize,
        names: &[&str],
    ) -> Result<TsType, String> {
        let snapshot = self.snapshot;
        let params = json!({"type":self.id});
        if self.tuple || snapshot.query("isArrayType", params.clone())? == true {
            // Only a single literal length guarantees that every projected
            // element exists. Rest and optional tuples have open/union lengths.
            if self.tuple {
                require_fixed_tuple_length(self.property("length")?.flags == 2048)?;
            }
            let args = snapshot.query("getTypeArguments", params)?;
            let mut types = args
                .as_array()
                .ok_or("TSRS: missing array arguments")?
                .iter()
                .map(|arg| snapshot.foreign(arg)?.materialize(stack, remaining, names))
                .collect::<Result<Vec<_>, String>>()?;
            if self.tuple {
                let tuple = TsType::Tuple(types);
                return Ok(if self.sequence_is_readonly()? {
                    TsType::Generic {
                        name: "Readonly".into(),
                        args: vec![tuple],
                    }
                } else {
                    tuple
                });
            }
            if types.len() != 1 {
                return Err("TSRS: expected an array element type".into());
            }
            let element = types.remove(0);
            return Ok(if self.sequence_is_readonly()? {
                TsType::Generic {
                    name: "ReadonlyArray".into(),
                    args: vec![element],
                }
            } else {
                TsType::Array(Box::new(element))
            });
        }
        let awaited = snapshot.query("getAwaitedType", params.clone())?;
        if !awaited.is_null() && awaited["id"] != self.id {
            let inner = snapshot
                .foreign(&awaited)?
                .materialize(stack, remaining, names)?;
            return Ok(TsType::Generic {
                name: "Promise".into(),
                args: vec![inner],
            });
        }
        let signatures = snapshot.query("getSignaturesOfType", json!({"type":self.id,"kind":0}))?;
        let properties = snapshot.query("getPropertiesOfType", params)?;
        let fields = properties.as_array().ok_or("TSRS: missing object fields")?;
        // A callable with properties cannot be represented as a Tangi record.
        if !fields.is_empty()
            && signatures.as_array().is_some_and(|s| !s.is_empty())
            && let Some(ty) = self.nominal_type()?
        {
            return Ok(ty);
        }
        match signatures
            .as_array()
            .ok_or("TSRS: missing signatures")?
            .as_slice()
        {
            [] => {}
            [sig] => {
                let (parameters, result) = self.callable_signature(sig, stack, remaining, names)?;
                return Ok(TsType::Function {
                    params: parameters,
                    return_type: Box::new(result),
                });
            }
            _ => {
                return Err(
                    "overloaded function value; invoke it before crossing the boundary".into(),
                );
            }
        }
        // Prefer a structural result even when a record also declares methods.
        // Recursive builders can still use per-call signatures. Discard frames
        // left by a failed projection, but keep the work charged to the budget.
        let depth = stack.len();
        let record = self.record(fields, stack, remaining, names);
        if record.is_err()
            && self.has_method(fields)?
            && let Some(ty) = self.nominal_type()?
        {
            stack.truncate(depth);
            return Ok(ty);
        }
        record
    }

    fn has_method(&self, fields: &[serde_json::Value]) -> Result<bool, String> {
        const METHOD: u64 = 1 << 13;
        if fields.iter().any(|field| {
            field["flags"]
                .as_u64()
                .is_some_and(|flags| flags & METHOD != 0)
        }) {
            return Ok(true);
        }
        // Only callable properties require extra TS queries. Bound those,
        // not the cheap method-flag scan above.
        for field in fields.iter().take(128) {
            if self
                .snapshot
                .symbol_type(&field["reference"])?
                .signature_count()?
                > 0
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn preserved_named_type(&self, names: &[&str]) -> Result<Option<TsType>, String> {
        let snapshot = self.snapshot;
        let data = snapshot
            .session
            .snapshot_data(snapshot.id)
            .map_err(|e| e.to_string())?;
        let project = tsrs_project::Handle(snapshot.project);
        let native = data
            .checker_state
            .registry
            .resolve_type(
                project,
                u32::try_from(self.id).map_err(|e| e.to_string())?,
                None,
            )
            .map_err(|e| e.to_string())?;
        if let Some(alias) = native.alias()
            && let Some(symbol) = alias.symbol()
            && symbol.name() == "Awaited"
            && alias.type_arguments().len() == 1
        {
            use tsrs_core::context::{CheckerLifetime, Context, with_checker_lifetime};
            let program = data.get_program(project).map_err(|e| e.to_string())?;
            let context = with_checker_lifetime(&Context::background(), CheckerLifetime::API);
            let mut checker = program.get_type_checker(&context);
            if Some(symbol)
                == checker.get_global_symbol_exported("Awaited", tsrs_ast::SymbolFlags::Type, None)
            {
                return Ok(Some(
                    super::exports::View::global(&mut checker).project(native, 1),
                ));
            }
        }
        if native
            .alias()
            .is_some_and(|alias| !alias.type_arguments().is_empty())
        {
            return Ok(None);
        }
        let Some(symbol) = native
            .alias()
            .and_then(|alias| alias.symbol())
            .or_else(|| native.symbol())
        else {
            return Ok(None);
        };
        let program = data.get_program(project).map_err(|e| e.to_string())?;
        // Error is a native nominal boundary value. Its standard-library
        // `cause?: unknown` is not a request to expose arbitrary unknown data.
        // Check declaration provenance so a user-defined Error remains structural.
        if symbol.name() == "Error"
            && symbol.declarations().iter().any(|declaration| {
                tsrs_ast::get_source_file_of_node(*declaration)
                    .is_some_and(|file| program.is_source_file_default_library(file.path()))
            })
        {
            return Ok(Some(TsType::Named("Error".into())));
        }
        if names.is_empty() {
            return Ok(None);
        }
        let file = program
            .get_source_file(snapshot.file.to_str().ok_or("non-UTF8 virtual file")?)
            .ok_or("missing virtual source file")?;
        let Some(locals) = file.locals() else {
            return Ok(None);
        };
        let mut checker = program.get_type_checker(&Default::default());
        for &name in names {
            let Some(local) = locals.lookup(name) else {
                continue;
            };
            let local = checker.skip_alias(local);
            let declared = checker.get_declared_type_of_symbol_exported(local);
            if local == symbol
                || declared == native
                || declared
                    .symbol()
                    .is_some_and(|carrier| Some(carrier) == native.symbol())
            {
                return Ok(Some(TsType::TangiNamed(name.into())));
            }
        }
        Ok(None)
    }

    fn nominal_type(&self) -> Result<Option<TsType>, String> {
        let display = self
            .snapshot
            .query("typeToString", json!({"type":self.id,"flags":0}))?;
        Ok(display
            .as_str()
            .filter(|s| s.starts_with(char::is_alphabetic))
            .map(|name| TsType::Named(name.into())))
    }

    fn record(
        &self,
        fields: &[serde_json::Value],
        stack: &mut Vec<u64>,
        remaining: &mut usize,
        names: &[&str],
    ) -> Result<TsType, String> {
        if fields.is_empty() || fields.len() > *remaining {
            return Err(
                "opaque or oversized object; select a member or use a typed wrapper".into(),
            );
        }
        let mut result = Vec::with_capacity(fields.len());
        for field in fields {
            let name = field["name"].as_str().ok_or("TSRS: missing field name")?;
            // TypeScript symbol names escape leading double underscores by
            // adding one underscore. The protocol exposes that internal name.
            let name = if name.starts_with("___") {
                &name[1..]
            } else {
                name
            };
            let ty = self
                .snapshot
                .symbol_type(&field["reference"])?
                .materialize(stack, remaining, names)
                .map_err(|error| format!("field `{name}`: {error}"))?;
            let optional = super::number(field, "flags")? & (1 << 24) != 0;
            result.push(ObjectField {
                name: name.into(),
                ty,
                optional,
            });
        }
        Ok(TsType::Object(result))
    }
}
