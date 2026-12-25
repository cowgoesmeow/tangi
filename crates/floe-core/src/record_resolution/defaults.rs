use std::collections::HashSet;
use std::path::PathBuf;

use crate::lexer::span::Span;
use crate::parser::ast::{Arg, Expr, ExprKind, RecordField, TypeDef};

use super::{Lookup, STRUCTURE_BUDGET, fields_for_emission};

pub(crate) enum InitializerError {
    Cycle { field: String, span: Span },
    Limit(Span),
}

type Initializer = (Option<PathBuf>, Span);

/// Type recursion is valid; only following an omitted initializer back into
/// itself is a cycle. Explicit fields and spreads terminate that expansion.
pub(crate) fn validate_default_initializers(
    name: &str,
    lookup: impl Fn(&str) -> Option<(Vec<String>, TypeDef)>,
) -> Result<(), InitializerError> {
    let mut state = Initializers {
        lookup: &lookup,
        active: HashSet::new(),
        complete: HashSet::new(),
        remaining: STRUCTURE_BUDGET,
    };
    if let Some(fields) = fields_for_emission(name, &lookup) {
        for field in &fields {
            state.field(field)?;
        }
    }
    Ok(())
}

struct Initializers<'a> {
    lookup: &'a Lookup<'a, ()>,
    active: HashSet<Initializer>,
    complete: HashSet<Initializer>,
    remaining: usize,
}

impl Initializers<'_> {
    fn field(&mut self, field: &RecordField) -> Result<(), InitializerError> {
        let Some(value) = &field.default else {
            return Ok(());
        };
        let key = (field.default_scope.clone(), value.span);
        if self.complete.contains(&key) {
            return Ok(());
        }
        if self.active.contains(&key) {
            return Err(InitializerError::Cycle {
                field: field.name.clone(),
                span: value.span,
            });
        }
        if self.active.len() >= 128 {
            return Err(InitializerError::Limit(value.span));
        }
        self.active.insert(key.clone());
        self.expr(value)?;
        self.active.remove(&key);
        self.complete.insert(key);
        Ok(())
    }

    fn expr(&mut self, value: &Expr) -> Result<(), InitializerError> {
        let mut result = Ok(());
        crate::walk::walk_expr(value, &mut |expr| {
            if result.is_err() {
                return;
            }
            if self.remaining == 0 {
                result = Err(InitializerError::Limit(expr.span));
                return;
            }
            self.remaining -= 1;
            if let ExprKind::Construct {
                type_name,
                args,
                spread: None,
                ..
            } = &expr.kind
            {
                result = self.construct(type_name, args);
            }
        });
        result
    }

    fn construct(&mut self, name: &str, args: &[Arg]) -> Result<(), InitializerError> {
        let Some(fields) = fields_for_emission(name, self.lookup) else {
            return Ok(());
        };
        for field in &fields {
            let provided = args
                .iter()
                .any(|arg| matches!(arg, Arg::Named { label, .. } if label == &field.name));
            if !provided {
                self.field(field)?;
            }
        }
        Ok(())
    }
}
