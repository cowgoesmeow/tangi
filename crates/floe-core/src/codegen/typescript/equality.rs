use serde_json::{Map, Value, json};

use crate::checker::Type;
use crate::codegen::DEEP_EQUAL_FN;
use crate::parser::ast::BinOp;
use crate::pretty::{self, Document};
use crate::type_layout::{ERROR_FIELD, VALUE_FIELD};

use super::generator::{TypeContext, TypeScriptGenerator};

impl TypeScriptGenerator<'_> {
    pub(super) fn equality(
        &mut self,
        op: BinOp,
        left: Document,
        right: Document,
        ty: &Type,
    ) -> Document {
        self.needs_deep_equal = true;
        let not = if op == BinOp::NotEq { "!" } else { "" };
        pretty::concat([
            pretty::str(format!("{not}{DEEP_EQUAL_FN}(")),
            left,
            pretty::str(", "),
            right,
            pretty::str(format!("{})", self.ctx.equality_argument(ty))),
        ])
    }
}

impl TypeContext {
    // Only Option paths equate the two JS sentinels. In particular a sibling
    // Settable field must still distinguish Clear from Unchanged.
    pub(super) fn equality_argument(&self, ty: &Type) -> String {
        self.option_paths(ty, &mut Vec::new())
            .map_or_else(String::new, |paths| format!(", {paths}"))
    }

    fn option_paths(&self, ty: &Type, active: &mut Vec<String>) -> Option<Value> {
        if let Some(inner) = ty.option_inner() {
            let mut paths = self
                .option_paths(inner, active)
                .unwrap_or_else(|| json!({}));
            paths["optional"] = Value::Bool(true);
            return Some(paths);
        }
        if let Type::Named(name) = ty {
            if active.contains(name) {
                return None;
            }
            let shape = crate::parse_validation::definition_type(self.type_defs.get(name)?)?;
            active.push(name.clone());
            let result = self.option_paths(&shape, active);
            active.pop();
            return result;
        }
        let mut fields = Map::new();
        let mut field = |key: &str, ty: &Type| {
            if let Some(child) = self.option_paths(ty, active) {
                fields.insert(key.into(), child);
            }
        };
        match ty {
            Type::Array(inner) | Type::Map { value: inner, .. } | Type::RecordMap { value: inner, .. } => {
                return self
                    .option_paths(inner, active)
                    .map(|item| json!({"item":item}));
            }
            Type::Record(entries) => {
                for (key, ty) in entries {
                    field(key, ty);
                }
            }
            Type::Tuple(items) => {
                for (index, ty) in items.iter().enumerate() {
                    field(&index.to_string(), ty);
                }
            }
            _ if ty.is_result() => {
                if let Some(ok) = ty.result_ok() {
                    field(VALUE_FIELD, ok);
                }
                if let Some(err) = ty.result_err() {
                    field(ERROR_FIELD, err);
                }
            }
            _ => return None,
        }
        (!fields.is_empty()).then(|| json!({"fields":fields}))
    }
}
