//! Reject demonstrably invalid applications without running user code or a
//! solver in the language server. Unknown inputs still have runtime guards;
//! `tangi verify` separately reasons about symbolic paths.
use std::collections::HashMap;

use crate::hir::{Argument, CallableId, Module, Resolution};
use crate::parser::ast::{
    Arg, BinOp, Contract, ContractKind, Expr, ExprKind, ForBlock, ItemKind, Param, Program, UnaryOp,
};
use crate::walk::walk_program;

use super::super::{Checker, ErrorCode};

struct Inputs<'a> {
    parameters: &'a [Param],
    clauses: &'a [Contract],
}

impl Checker {
    pub(in crate::checker) fn check_call_contracts(&mut self, program: &Program) {
        let hir = self.expr_types.resolution_mut();
        let contracts = entry_contracts(hir, program, &self.resolved_imports);
        if contracts.is_empty() {
            return;
        }
        let mut errors = Vec::new();
        let mut pipes = HashMap::new();
        walk_program(program, &mut |node| {
            if let ExprKind::Pipe { left, right } = &node.kind {
                pipes.insert(right.id, left.as_ref());
            }
            let Some(call) = hir.calls.get(&node.id) else {
                return;
            };
            let Some(inputs) = contracts.get(&call.target) else {
                return;
            };
            let pipe = pipes.get(&node.id).copied();
            let actual = |name: &str| {
                let index = inputs.parameters.iter().position(|p| p.name == name)?;
                let expression = match call.arguments.get(index) {
                    Some(Argument::Source(i)) => source(hir, node, *i)?,
                    Some(Argument::Pipe) => pipe?,
                    Some(Argument::Default) | None => inputs.parameters[index].default.as_ref()?,
                };
                evaluate(expression, &|_| None)
            };
            for clause in inputs.clauses {
                if clause.kind != ContractKind::Ensures
                    && evaluate(&clause.condition, &actual) == Some(Value::Bool(false))
                {
                    let name = &hir.declaration(call.target.0).name;
                    let kind = if clause.kind == ContractKind::Requires {
                        "requires"
                    } else {
                        "invariant"
                    };
                    errors.push((
                        node.span,
                        format!("call to `{name}` violates its `{kind}` clause"),
                    ));
                }
            }
        });
        for (span, message) in errors {
            self.emit_error_with_help(
                message,
                span,
                ErrorCode::ContractViolation,
                "these arguments make the condition false",
                "supply arguments satisfying the function's entry contract",
            );
        }
    }
}

fn entry_contracts<'a>(
    hir: &mut Resolution,
    program: &'a Program,
    imports: &'a HashMap<String, crate::resolve::ResolvedImports>,
) -> HashMap<CallableId, Inputs<'a>> {
    let mut contracts = HashMap::new();
    for item in &program.items {
        match &item.kind {
            ItemKind::Function(function) if has_entry(&function.contracts) => {
                let id = CallableId(hir.binding(&function.name, Some(item.span)));
                contracts.insert(
                    id,
                    Inputs {
                        parameters: &function.params,
                        clauses: &function.contracts,
                    },
                );
            }
            ItemKind::ForBlock(block) => index_methods(hir, block, &Module::Local, &mut contracts),
            ItemKind::Import(import) => {
                let Some(source) = imports.get(&import.source) else {
                    continue;
                };
                for block in &source.for_blocks {
                    let Some(owner) = block.type_name.base_name() else {
                        continue;
                    };
                    let path = source
                        .origins
                        .get(&owner)
                        .map_or_else(|| import.source.clone().into(), |(path, _)| path.clone());
                    index_methods(hir, block, &Module::Source(path), &mut contracts);
                }
                for function in &source.function_decls {
                    if !has_entry(&function.contracts) {
                        continue;
                    }
                    for spec in import.specifiers.iter().filter(|s| s.name == function.name) {
                        let local = spec.alias.as_ref().unwrap_or(&spec.name);
                        let id = CallableId(hir.binding(local, Some(spec.span)));
                        contracts.insert(
                            id,
                            Inputs {
                                parameters: &function.params,
                                clauses: &function.contracts,
                            },
                        );
                    }
                }
            }
            _ => {}
        }
    }
    contracts
}

fn index_methods<'a>(
    hir: &Resolution,
    block: &'a ForBlock,
    module: &Module,
    contracts: &mut HashMap<CallableId, Inputs<'a>>,
) {
    let Some(owner) = block.type_name.base_name() else {
        return;
    };
    for function in &block.functions {
        if has_entry(&function.contracts)
            && let Some(id) = hir.method(&owner, &function.name)
            && &hir.declaration(id.0).module == module
            && hir.declaration(id.0).span == Some(block.span)
        {
            contracts.insert(
                id,
                Inputs {
                    parameters: &function.params,
                    clauses: &function.contracts,
                },
            );
        }
    }
}

fn has_entry(contracts: &[Contract]) -> bool {
    contracts.iter().any(|c| c.kind != ContractKind::Ensures)
}

fn source<'a>(hir: &Resolution, node: &'a Expr, mut index: usize) -> Option<&'a Expr> {
    let ExprKind::Call { callee, args, .. } = &node.kind else {
        return None;
    };
    if hir
        .dispatch
        .get(&callee.id)
        .is_some_and(|d| d.receiver_argument)
        && let ExprKind::Member { object, .. } = &callee.kind
    {
        if index == 0 {
            return Some(object);
        }
        index -= 1;
    }
    let (Arg::Positional(value) | Arg::Named { value, .. }) = args.get(index)?;
    Some(value)
}

#[derive(Clone, Copy, PartialEq)]
enum Value {
    Number(f64),
    Bool(bool),
}

fn evaluate(expr: &Expr, lookup: &dyn Fn(&str) -> Option<Value>) -> Option<Value> {
    use Value::{Bool, Number};
    match &expr.kind {
        ExprKind::Number(n) => n.parse().ok().map(Number),
        ExprKind::Bool(b) => Some(Bool(*b)),
        ExprKind::Identifier(name) => lookup(name),
        ExprKind::Grouped(inner) => evaluate(inner, lookup),
        ExprKind::Unary { op, operand } => match (op, evaluate(operand, lookup)?) {
            (UnaryOp::Not, Bool(b)) => Some(Bool(!b)),
            (UnaryOp::Neg, Number(n)) => Some(Number(-n)),
            _ => None,
        },
        ExprKind::Binary { left, op, right } => {
            let a = evaluate(left, lookup)?;
            match (op, a) {
                (BinOp::And, Bool(false)) | (BinOp::Or, Bool(true)) => return Some(a),
                _ => {}
            }
            let b = evaluate(right, lookup)?;
            Some(match (op, a, b) {
                (BinOp::Eq, _, _) => Bool(a == b),
                (BinOp::NotEq, _, _) => Bool(a != b),
                (BinOp::And | BinOp::Or, Bool(_), Bool(_)) => b,
                (BinOp::Lt, Number(x), Number(y)) => Bool(x < y),
                (BinOp::LtEq, Number(x), Number(y)) => Bool(x <= y),
                (BinOp::Gt, Number(x), Number(y)) => Bool(x > y),
                (BinOp::GtEq, Number(x), Number(y)) => Bool(x >= y),
                (BinOp::Add, Number(x), Number(y)) => Number(x + y),
                (BinOp::Sub, Number(x), Number(y)) => Number(x - y),
                (BinOp::Mul, Number(x), Number(y)) => Number(x * y),
                (BinOp::Div, Number(x), Number(y)) => Number(x / y),
                (BinOp::Mod, Number(x), Number(y)) => Number(x % y),
                _ => return None,
            })
        }
        _ => None,
    }
}
