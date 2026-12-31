use crate::parser::ast::{
    Arg, BinOp, ConstBinding, Expr, ExprKind, FunctionDecl, ItemKind, Program, UnaryOp,
};
use std::collections::HashMap;

#[derive(Default)]
pub(crate) struct BrandConstants {
    values: HashMap<String, Expr>,
    functions: HashMap<String, FunctionDecl>,
    definitions: HashMap<String, crate::lexer::span::Span>,
    producers: HashMap<String, BrandConstants>,
}

#[derive(Clone, Debug, PartialEq)]
enum Value {
    Number(f64),
    String(String),
    Bool(bool),
    Unit,
    Check(bool),
}

impl BrandConstants {
    pub(super) fn definition(&self, name: &str) -> Option<crate::lexer::span::Span> {
        self.definitions.get(name).copied()
    }
    pub(super) fn collect_producer(&mut self, name: &str, program: &Program) {
        if !self.producers.contains_key(name) {
            let mut scope = BrandConstants::default();
            scope.collect(program);
            self.producers.insert(name.to_owned(), scope);
        }
    }

    pub(super) fn expression(&self, name: &str) -> Option<&Expr> {
        self.values.get(name)
    }

    pub(super) fn constant_type(&self, name: &str) -> Option<crate::checker::Type> {
        let value = self.values.get(name)?;
        let mut budget = 256;
        match self.eval(value, &HashMap::new(), &mut budget).ok()? {
            Value::Number(_) => Some(crate::checker::Type::Number),
            Value::String(_) => Some(crate::checker::Type::String),
            Value::Bool(_) => Some(crate::checker::Type::Bool),
            _ => None,
        }
    }
    pub(super) fn collect(&mut self, program: &Program) {
        self.values.clear();
        self.definitions.clear();
        self.functions.clear();
        for item in &program.items {
            match &item.kind {
                ItemKind::Const(decl) if !decl.mutable => {
                    if let ConstBinding::Name(name) = &decl.binding {
                        self.values.insert(name.clone(), decl.value.clone());
                        self.definitions.insert(name.clone(), item.span);
                    }
                }
                ItemKind::Function(function) => {
                    self.functions
                        .insert(function.name.clone(), function.clone());
                }
                _ => {}
            }
        }
    }

    pub(super) fn validate(
        &self,
        value: &Expr,
        predicates: impl Iterator<Item = Expr>,
        producer: Option<&str>,
    ) -> Result<bool, ()> {
        let mut budget = 256;
        let value = self.eval(value, &HashMap::new(), &mut budget)?;
        let scope = match producer {
            Some(name) => self.producers.get(name).ok_or(())?,
            None => self,
        };
        for predicate in predicates {
            match scope.invoke(
                &predicate,
                vec![value.clone()],
                &HashMap::new(),
                &mut budget,
            )? {
                Value::Bool(true) | Value::Check(true) => {}
                Value::Bool(false) | Value::Check(false) => return Ok(false),
                _ => return Err(()),
            }
        }
        Ok(true)
    }

    fn invoke(
        &self,
        predicate: &Expr,
        values: Vec<Value>,
        outer: &HashMap<String, Value>,
        budget: &mut usize,
    ) -> Result<Value, ()> {
        if *budget == 0 {
            return Err(());
        }
        *budget -= 1;
        let (params, body, lexical_bindings) = match &predicate.kind {
            ExprKind::Arrow { params, body, .. } => (params.as_slice(), body.as_ref(), Some(outer)),
            ExprKind::Identifier(name) => {
                if let Some(function) = self.functions.get(name) {
                    (function.params.as_slice(), function.body.as_ref(), None)
                } else if let Some(value) = self.values.get(name) {
                    return self.invoke(value, values, &HashMap::new(), budget);
                } else {
                    return Err(());
                }
            }
            ExprKind::Grouped(inner) => return self.invoke(inner, values, outer, budget),
            _ => return Err(()),
        };
        if params.len() != values.len() {
            return Err(());
        }
        let mut bindings = lexical_bindings.cloned().unwrap_or_default();
        for (param, value) in params.iter().zip(values) {
            if param.destructure.is_some() || param.default.is_some() {
                return Err(());
            }
            bindings.insert(param.name.clone(), value);
        }
        self.eval(body, &bindings, budget)
    }

    fn eval(
        &self,
        expression: &Expr,
        bindings: &HashMap<String, Value>,
        budget: &mut usize,
    ) -> Result<Value, ()> {
        if *budget == 0 {
            return Err(());
        }
        *budget -= 1;
        match &expression.kind {
            ExprKind::Number(number) => number
                .replace('_', "")
                .parse()
                .map(Value::Number)
                .map_err(|_| ()),
            ExprKind::String(value) => Ok(Value::String(value.clone())),
            ExprKind::Bool(value) => Ok(Value::Bool(*value)),
            ExprKind::Unit => Ok(Value::Unit),
            ExprKind::Identifier(name) => {
                if let Some(value) = bindings.get(name) {
                    return Ok(value.clone());
                }
                self.eval(self.values.get(name).ok_or(())?, &HashMap::new(), budget)
            }
            ExprKind::Grouped(inner) => self.eval(inner, bindings, budget),
            ExprKind::Unary { op, operand } => match (op, self.eval(operand, bindings, budget)?) {
                (UnaryOp::Not, Value::Bool(value)) => Ok(Value::Bool(!value)),
                (UnaryOp::Neg, Value::Number(value)) => Ok(Value::Number(-value)),
                _ => Err(()),
            },
            ExprKind::Binary { left, op, right } => {
                let left = self.eval(left, bindings, budget)?;
                match (op, &left) {
                    (BinOp::And, Value::Bool(false)) => return Ok(Value::Bool(false)),
                    (BinOp::Or, Value::Bool(true)) => return Ok(Value::Bool(true)),
                    _ => {}
                }
                let right = self.eval(right, bindings, budget)?;
                match (left, op, right) {
                    (Value::Number(a), op, Value::Number(b)) => Ok(match op {
                        BinOp::Add => Value::Number(a + b),
                        BinOp::Sub => Value::Number(a - b),
                        BinOp::Mul => Value::Number(a * b),
                        BinOp::Div => Value::Number(a / b),
                        BinOp::Mod => Value::Number(a % b),
                        BinOp::Eq => Value::Bool(a == b),
                        BinOp::NotEq => Value::Bool(a != b),
                        BinOp::Lt => Value::Bool(a < b),
                        BinOp::Gt => Value::Bool(a > b),
                        BinOp::LtEq => Value::Bool(a <= b),
                        BinOp::GtEq => Value::Bool(a >= b),
                        _ => return Err(()),
                    }),
                    (Value::String(a), BinOp::Add, Value::String(b)) => {
                        if a.len()
                            .checked_add(b.len())
                            .is_none_or(|length| length > 65536)
                        {
                            return Err(());
                        }
                        Ok(Value::String(a + &b))
                    }
                    (Value::String(a), op, Value::String(b)) => {
                        let (a, b): (Vec<_>, Vec<_>) =
                            (a.encode_utf16().collect(), b.encode_utf16().collect());
                        Ok(Value::Bool(match op {
                            BinOp::Eq => a == b,
                            BinOp::NotEq => a != b,
                            BinOp::Lt => a < b,
                            BinOp::Gt => a > b,
                            BinOp::LtEq => a <= b,
                            BinOp::GtEq => a >= b,
                            _ => return Err(()),
                        }))
                    }
                    (Value::Bool(a), op, Value::Bool(b)) => Ok(Value::Bool(match op {
                        BinOp::And => a && b,
                        BinOp::Or => a || b,
                        BinOp::Eq => a == b,
                        BinOp::NotEq => a != b,
                        _ => return Err(()),
                    })),
                    _ => Err(()),
                }
            }
            ExprKind::Member { object, field } if field == "length" => {
                let Value::String(value) = self.eval(object, bindings, budget)? else {
                    return Err(());
                };
                Ok(Value::Number(value.encode_utf16().count() as f64))
            }
            ExprKind::If {
                branches,
                otherwise,
            } => {
                for branch in branches {
                    match self.eval(&branch.condition, bindings, budget)? {
                        Value::Bool(true) => return self.eval(&branch.body, bindings, budget),
                        Value::Bool(false) => {}
                        _ => return Err(()),
                    }
                }
                self.eval(otherwise, bindings, budget)
            }
            ExprKind::Block(items) => {
                let mut scope = bindings.clone();
                let mut result = Value::Unit;
                for item in items {
                    match &item.kind {
                        ItemKind::Const(decl) if !decl.mutable => {
                            let ConstBinding::Name(name) = &decl.binding else {
                                return Err(());
                            };
                            let value = self.eval(&decl.value, &scope, budget)?;
                            scope.insert(name.clone(), value);
                            result = Value::Unit;
                        }
                        ItemKind::Expr(value) => result = self.eval(value, &scope, budget)?,
                        _ => return Err(()),
                    }
                }
                Ok(result)
            }
            ExprKind::Construct {
                type_name,
                args,
                spread: None,
                ..
            } if type_name == "Ok" || type_name == "Err" => {
                if args.len() > 1 {
                    return Err(());
                }
                for arg in args {
                    self.eval(argument(arg)?, bindings, budget)?;
                }
                Ok(Value::Check(type_name == "Ok"))
            }
            ExprKind::Call {
                callee,
                args,
                type_args,
            } if type_args.is_empty() => {
                let values = args
                    .iter()
                    .map(|arg| self.eval(argument(arg)?, bindings, budget))
                    .collect::<Result<Vec<_>, _>>()?;
                if let ExprKind::Member { object, field } = &callee.kind {
                    let Value::String(value) = self.eval(object, bindings, budget)? else {
                        return Err(());
                    };
                    let [Value::String(argument)] = values.as_slice() else {
                        return Err(());
                    };
                    return Ok(Value::Bool(match field.as_str() {
                        "startsWith" => value.starts_with(argument),
                        "endsWith" => value.ends_with(argument),
                        "includes" => value.contains(argument),
                        _ => return Err(()),
                    }));
                }
                self.invoke(callee, values, bindings, budget)
            }
            _ => Err(()),
        }
    }
}

fn argument(arg: &Arg) -> Result<&Expr, ()> {
    match arg {
        Arg::Positional(value) if !matches!(value.kind, ExprKind::Spread(_)) => Ok(value),
        _ => Err(()),
    }
}
