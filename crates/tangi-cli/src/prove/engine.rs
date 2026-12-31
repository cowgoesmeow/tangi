use super::smt::{Sexp, Smt, and};
use super::types::{Ty, Types};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::fmt::Write as _;
use tangi_core::parser::ast::{
    Arg, BinOp, ConstBinding, ConstDecl, ContractKind, Expr, ExprKind, FunctionDecl, IfBranch,
    Item, ItemKind, LiteralPattern, MatchArm, Param, Pattern, PatternKind, Program, TestBlock,
    TestStatement, TypeDef, UnaryOp, VariantPatternFields,
};

#[derive(Clone)]
pub(super) struct Term {
    pub text: String,
    pub ty: Ty,
}
impl Term {
    fn integer_literal(value: &str) -> Result<Self> {
        ensure!(
            value.bytes().all(|byte| byte.is_ascii_digit())
                && (!value.starts_with('0') || value == "0"),
            "only decimal integer constants are supported"
        );
        let integer = value.parse::<i64>()?;
        ensure!(
            integer <= 2147483648,
            "constant outside the signed32 literal domain"
        );
        Ok(Self {
            text: integer.to_string(),
            ty: Ty::Int,
        })
    }
}

type Env = HashMap<String, Term>;
fn no_obligations() -> Value {
    json!({"status":"not_applicable","reason":"no verification obligations"})
}

pub(super) struct Engine<'a> {
    pub functions: HashMap<String, &'a FunctionDecl>,
    pub constants: HashMap<String, &'a ConstDecl>,
    globals: Env,
    pub properties: HashMap<String, &'a TestBlock>,
    pub types: Types<'a>,
    pub smt: Smt,
    pub declarations: String,
    pub goals: Vec<String>,
    pub assumptions: Vec<String>,
    pub entry_goals: Vec<String>,
    domains: Vec<String>,
    pub inputs: Vec<(String, Term)>,
    pub legacy_spec: Option<Value>,
    stack: Vec<String>,
    remaining: usize,
    remaining_bytes: usize,
}

impl<'a> Engine<'a> {
    pub fn new(program: &'a Program) -> Result<Self> {
        let mut engine = Self {
            functions: HashMap::new(),
            constants: HashMap::new(),
            globals: Env::new(),
            properties: HashMap::new(),
            types: Types {
                declarations: HashMap::new(),
            },
            smt: Smt::default(),
            declarations: String::new(),
            goals: vec![],
            assumptions: vec![],
            entry_goals: vec![],
            domains: vec![],
            inputs: vec![],
            legacy_spec: None,
            stack: vec![],
            remaining: 16384,
            remaining_bytes: 8 * 1024 * 1024,
        };
        for item in &program.items {
            match &item.kind {
                ItemKind::Function(function) => {
                    ensure!(
                        engine
                            .functions
                            .insert(function.name.clone(), function)
                            .is_none(),
                        "duplicate function {}",
                        function.name
                    );
                }
                ItemKind::Const(binding) => {
                    ensure!(
                        !binding.mutable,
                        "mutable global state is unsupported in proofs"
                    );
                    let ConstBinding::Name(name) = &binding.binding else {
                        bail!("global destructuring is unsupported in proofs")
                    };
                    ensure!(
                        engine.constants.insert(name.clone(), binding).is_none(),
                        "duplicate constant {name}"
                    );
                }
                ItemKind::TypeDecl(declaration) => {
                    ensure!(
                        engine
                            .types
                            .declarations
                            .insert(&declaration.name, declaration)
                            .is_none(),
                        "duplicate type {}",
                        declaration.name
                    );
                }
                ItemKind::ForBlock(group) => {
                    ensure!(
                        group.trait_name.is_none(),
                        "trait implementations are unsupported in proofs"
                    );
                    let name = group
                        .type_name
                        .base_name()
                        .context("unsupported declaration group")?;
                    for function in &group.functions {
                        ensure!(
                            engine
                                .functions
                                .insert(format!("{name}.{}", function.name), function)
                                .is_none(),
                            "duplicate grouped function"
                        );
                    }
                }
                ItemKind::TestBlock(property) => {
                    if !property.params.is_empty() {
                        ensure!(
                            engine
                                .properties
                                .insert(property.name.clone(), property)
                                .is_none(),
                            "duplicate property {}",
                            property.name
                        );
                    }
                }
                _ => bail!(
                    "proof files support local functions, types, declaration groups and tests only"
                ),
            }
        }
        ensure!(
            engine
                .properties
                .keys()
                .all(|name| !engine.functions.contains_key(name)),
            "ambiguous function/property verification target"
        );
        Ok(engine)
    }
    fn initialize(&mut self) -> Result<()> {
        let mut constants = self.constants.keys().cloned().collect::<Vec<_>>();
        constants.sort();
        for name in constants {
            self.constant(&name)?;
        }
        Ok(())
    }
    fn constant(&mut self, name: &str) -> Result<Term> {
        if let Some(value) = self.globals.get(name) {
            return Ok(value.clone());
        }
        let key = format!("constant:{name}");
        ensure!(!self.stack.contains(&key), "recursive constant {name}");
        let binding = self.constants[name];
        let annotation = binding
            .type_ann
            .as_ref()
            .map(|ty| self.types.resolve(Some(ty)))
            .transpose()?;
        self.stack.push(key);
        let before = self.goals.len();
        let value = self.eval(&binding.value, &Env::new(), annotation.as_ref(), "true")?;
        self.entry_goals.extend(self.goals.drain(before..));
        self.stack.pop();
        self.globals.insert(name.to_owned(), value.clone());
        Ok(value)
    }

    pub fn function(&self, name: &str) -> Result<&'a FunctionDecl> {
        self.functions
            .get(name)
            .copied()
            .with_context(|| format!("missing function {name}"))
    }
    pub fn param_ty(&self, param: &Param, function: &FunctionDecl) -> Result<Ty> {
        if param.name == "self" && param.type_ann.is_none() {
            let owner = self
                .functions
                .iter()
                .find(|(_, candidate)| std::ptr::eq(**candidate, function))
                .and_then(|(name, _)| name.rsplit_once('.').map(|(owner, _)| owner))
                .context("self parameter requires a declaration group")?;
            self.types.named(owner)
        } else {
            self.types.resolve(param.type_ann.as_ref())
        }
    }

    pub fn parameters(&mut self, params: &[Param], function: Option<&FunctionDecl>) -> Result<Env> {
        let mut env = Env::new();
        for (index, param) in params.iter().enumerate() {
            ensure!(
                param.default.is_none() && param.destructure.is_none(),
                "parameter defaults and destructuring are unsupported"
            );
            let ty = if let Some(function) = function {
                self.param_ty(param, function)?
            } else {
                self.types.resolve(param.type_ann.as_ref())?
            };
            let text = format!("p{index}");
            let sort = self.smt.sort(&ty);
            writeln!(self.declarations, "(declare-const {text} {sort})")?;
            self.domains.push(self.smt.domain(&ty, &text));
            let term = Term { text, ty };
            ensure!(
                env.insert(param.name.clone(), term.clone()).is_none(),
                "duplicate parameter"
            );
            self.inputs.push((param.name.clone(), term));
        }
        Ok(env)
    }
    fn signature(&self, function: &FunctionDecl) -> Result<Ty> {
        ensure!(
            !function.async_fn && function.type_params.is_empty(),
            "async or generic function {} is unsupported",
            function.name
        );
        self.types.resolve(function.return_type.as_ref())
    }
    pub fn native(&mut self, name: &str) -> Result<Term> {
        self.initialize()?;
        if let Some(property) = self.properties.get(name).copied() {
            let mut env = self.parameters(&property.params, None)?;
            for statement in &property.body {
                match statement {
                    TestStatement::Let(binding, _) => self.binding(binding, &mut env, "true")?,
                    TestStatement::Assert(expression, _) => {
                        let term = self.eval(expression, &env, Some(&Ty::Bool), "true")?;
                        self.obligation("true", &term.text);
                    }
                    TestStatement::Expr(expression) => {
                        self.eval(expression, &env, None, "true")?;
                    }
                }
            }
            ensure!(!self.goals.is_empty(), "property has no proof obligations");
            return Ok(Term {
                text: "true".into(),
                ty: Ty::Bool,
            });
        }
        let function = self.function(name)?;
        let env = self.parameters(&function.params, Some(function))?;
        self.stack.push(name.into());
        let result_ty = self.signature(function)?;
        for contract in &function.contracts {
            if matches!(
                contract.kind,
                ContractKind::Requires | ContractKind::Invariant
            ) {
                let before = self.goals.len();
                let term = self.eval(&contract.condition, &env, Some(&Ty::Bool), "true")?;
                self.entry_goals.extend(self.goals.drain(before..));
                self.assumptions.push(term.text);
            }
        }
        let result = self.eval(&function.body, &env, Some(&result_ty), "true")?;
        self.exits(function, &env, &result, "true")?;
        self.stack.pop();
        Ok(result)
    }
    pub fn legacy(&mut self, name: &str, requires: Option<&str>, ensures: &str) -> Result<Term> {
        self.initialize()?;
        let function = self.function(name)?;
        let env = self.parameters(&function.params, Some(function))?;
        let args = function
            .params
            .iter()
            .map(|param| env[&param.name].clone())
            .collect::<Vec<_>>();
        if let Some(predicate) = requires {
            let before = self.goals.len();
            let term = self.invoke(predicate, &args, "true")?;
            self.entry_goals.extend(self.goals.drain(before..));
            ensure!(
                term.ty == Ty::Bool,
                "requires predicate must return boolean"
            );
            self.assumptions.push(term.text);
        }
        let result = self.invoke(name, &args, "true")?;
        let mut arguments = args;
        arguments.push(Term {
            text: "output".into(),
            ty: result.ty.clone(),
        });
        let before_ensures = self.goals.len();
        let goal = self.invoke(ensures, &arguments, "true")?;
        ensure!(goal.ty == Ty::Bool, "ensures predicate must return boolean");
        self.legacy_spec = Some(
            json!({"requires":self.assumptions,"requiresObligations":self.entry_goals,"ensures":goal.text,"ensuresObligations":self.goals[before_ensures..]}),
        );
        self.goals.push(goal.text);
        Ok(result)
    }
    fn obligation(&mut self, path: &str, condition: &str) {
        self.goals.push(format!("(=> {path} {condition})"));
    }
    fn exits(
        &mut self,
        function: &FunctionDecl,
        env: &Env,
        result: &Term,
        path: &str,
    ) -> Result<()> {
        for contract in &function.contracts {
            if matches!(
                contract.kind,
                ContractKind::Ensures | ContractKind::Invariant
            ) {
                let mut scope = env.clone();
                if contract.kind == ContractKind::Ensures {
                    scope.insert("result".into(), result.clone());
                }
                let term = self.eval(&contract.condition, &scope, Some(&Ty::Bool), path)?;
                self.obligation(path, &term.text);
            }
        }
        Ok(())
    }
    pub fn invoke(&mut self, name: &str, args: &[Term], path: &str) -> Result<Term> {
        ensure!(
            !self.stack.iter().any(|entry| entry == name),
            "recursive calls are unsupported: {name}"
        );
        let function = self.function(name)?;
        let result_ty = self.signature(function)?;
        ensure!(
            args.len() == function.params.len(),
            "wrong argument count for {name}"
        );
        let mut env = Env::new();
        for (param, argument) in function.params.iter().zip(args) {
            ensure!(
                param.default.is_none() && param.destructure.is_none(),
                "unsupported parameter {}",
                param.name
            );
            ensure!(
                self.param_ty(param, function)? == argument.ty,
                "argument type shape changed for {name}.{}",
                param.name
            );
            env.insert(param.name.clone(), argument.clone());
        }
        self.stack.push(name.into());
        for contract in &function.contracts {
            if matches!(
                contract.kind,
                ContractKind::Requires | ContractKind::Invariant
            ) {
                let term = self.eval(&contract.condition, &env, Some(&Ty::Bool), path)?;
                self.obligation(path, &term.text);
            }
        }
        let result = self.eval(&function.body, &env, Some(&result_ty), path)?;
        self.exits(function, &env, &result, path)?;
        self.stack.pop();
        Ok(result)
    }
    fn binding(&mut self, binding: &ConstDecl, env: &mut Env, path: &str) -> Result<()> {
        let expected = binding
            .type_ann
            .as_ref()
            .map(|ty| self.types.resolve(Some(ty)))
            .transpose()?;
        let value = self.eval(&binding.value, env, expected.as_ref(), path)?;
        match &binding.binding {
            ConstBinding::Name(name) => {
                env.insert(name.clone(), value);
            }
            ConstBinding::Object(fields) => {
                for field in fields {
                    let name = field.alias.as_ref().unwrap_or(&field.field);
                    let selected = self.field(&value, &field.field)?;
                    env.insert(name.clone(), selected);
                }
            }
            ConstBinding::Tuple(_) => bail!("unsupported binding destructuring"),
        }
        Ok(())
    }
    fn field(&mut self, value: &Term, field: &str) -> Result<Term> {
        let (index, (_, ty)) = value
            .ty
            .fields()?
            .iter()
            .enumerate()
            .find(|(_, (name, _))| name == field)
            .context("unknown record field")?;
        Ok(Term {
            text: self.smt.selector(&value.ty, 0, index, &value.text),
            ty: ty.clone(),
        })
    }
    pub fn eval(
        &mut self,
        expression: &Expr,
        env: &Env,
        expected: Option<&Ty>,
        path: &str,
    ) -> Result<Term> {
        ensure!(
            self.remaining > 0,
            "proof expression exceeds the symbolic expansion limit"
        );
        self.remaining -= 1;
        let value = match &expression.kind {
            ExprKind::Bool(value) => Term {
                text: value.to_string(),
                ty: Ty::Bool,
            },
            ExprKind::Number(value) => Term::integer_literal(value)?,
            ExprKind::Identifier(name) if env.contains_key(name) => env[name].clone(),
            ExprKind::Identifier(name) if self.constants.contains_key(name) => {
                self.constant(name)?
            }
            ExprKind::Identifier(name) => self.construct(name, &[], None, expected, env, path)?,
            ExprKind::Grouped(inner) => self.eval(inner, env, expected, path)?,
            ExprKind::Block(items) => self.eval_block(items, env, expected, path)?,
            ExprKind::Unary { op, operand } => {
                let ty = if *op == UnaryOp::Not {
                    Ty::Bool
                } else {
                    Ty::Int
                };
                let inner = self.eval(operand, env, Some(&ty), path)?;
                Term {
                    text: format!(
                        "({} {})",
                        if *op == UnaryOp::Not { "not" } else { "-" },
                        inner.text
                    ),
                    ty,
                }
            }
            ExprKind::Binary { left, op, right } => self.eval_binary(left, op, right, env, path)?,
            ExprKind::If {
                branches,
                otherwise,
            } => self.eval_branches(branches, otherwise, env, expected, path)?,
            ExprKind::Member { object, field } => {
                if let Some(name) = qualified(expression) {
                    if !root_bound(object, env) {
                        self.construct(&name, &[], None, expected, env, path)?
                    } else {
                        let object = self.eval(object, env, None, path)?;
                        self.field(&object, field)?
                    }
                } else {
                    let object = self.eval(object, env, None, path)?;
                    self.field(&object, field)?
                }
            }
            ExprKind::Construct {
                type_name,
                args,
                spread,
                ..
            } => self.construct(type_name, args, spread.as_deref(), expected, env, path)?,
            ExprKind::Object(fields) => self.eval_object(fields, env, expected, path)?,
            ExprKind::Call {
                callee,
                type_args,
                args,
            } => {
                ensure!(type_args.is_empty(), "generic calls are unsupported");
                self.eval_call(callee, args, env, expected, path)?
            }
            ExprKind::Match { subject, arms } => {
                self.eval_arms(subject, arms, env, expected, path)?
            }
            _ => bail!(
                "unsupported expression at line {}: proofs require pure, finite expressions",
                expression.span.line
            ),
        };
        if let Some(expected) = expected {
            ensure!(
                &value.ty == expected,
                "expression type shape mismatch at line {}",
                expression.span.line
            );
        }
        // A chain of bindings like x = previous + previous doubles the term
        // at each step, even though its source and AST grow linearly.
        self.remaining_bytes = self
            .remaining_bytes
            .checked_sub(value.text.len() + path.len())
            .context("proof exceeds the symbolic text budget")?;
        Ok(value)
    }
    fn eval_block(
        &mut self,
        items: &[Item],
        env: &Env,
        expected: Option<&Ty>,
        path: &str,
    ) -> Result<Term> {
        let mut scope = env.clone();
        let mut result = None;
        for (index, item) in items.iter().enumerate() {
            match &item.kind {
                ItemKind::Const(binding) => self.binding(binding, &mut scope, path)?,
                ItemKind::Expr(inner) => {
                    result = Some(self.eval(
                        inner,
                        &scope,
                        if index + 1 == items.len() {
                            expected
                        } else {
                            None
                        },
                        path,
                    )?);
                }
                _ => bail!("unsupported statement in a pure proof function"),
            }
        }
        ensure!(
            matches!(items.last().map(|item| &item.kind), Some(ItemKind::Expr(_))),
            "proof block must end with an expression"
        );
        result.context("empty proof block")
    }

    fn eval_binary(
        &mut self,
        left: &Expr,
        op: &BinOp,
        right: &Expr,
        env: &Env,
        path: &str,
    ) -> Result<Term> {
        let operand_ty = match op {
            BinOp::And | BinOp::Or => Some(Ty::Bool),
            BinOp::Add
            | BinOp::Sub
            | BinOp::Mul
            | BinOp::Lt
            | BinOp::Gt
            | BinOp::LtEq
            | BinOp::GtEq => Some(Ty::Int),
            _ => None,
        };
        let (left, right) = if operand_ty.is_none() && needs_context(left) && !needs_context(right)
        {
            let right = self.eval(right, env, None, path)?;
            let left = self.eval(left, env, Some(&right.ty), path)?;
            (left, right)
        } else {
            let left = self.eval(left, env, operand_ty.as_ref(), path)?;
            let right_path = match op {
                BinOp::And => format!("(and {path} {})", left.text),
                BinOp::Or => format!("(and {path} (not {}))", left.text),
                _ => path.to_owned(),
            };
            let right = self.eval(right, env, Some(&left.ty), &right_path)?;
            (left, right)
        };
        ensure!(left.ty == right.ty, "binary operand types differ");
        if matches!(op, BinOp::Eq | BinOp::NotEq) {
            // SMT datatype equality compares fields; JS compares object references.
            let scalar = match &left.ty {
                Ty::Bool | Ty::Int => true,
                Ty::Enum(name, variants) if name == "Option" => {
                    variants.iter().any(|(tag, fields)| {
                        tag == "Some" && matches!(fields.as_slice(), [(_, Ty::Bool | Ty::Int)])
                    })
                }
                _ => false,
            };
            ensure!(
                scalar,
                "object identity is unsupported in proofs; compare scalar fields explicitly"
            );
        }
        let operator = match op {
            BinOp::Add => "+",
            BinOp::Sub => "-",
            BinOp::Eq => "=",
            BinOp::NotEq => "distinct",
            BinOp::Lt => "<",
            BinOp::Gt => ">",
            BinOp::LtEq => "<=",
            BinOp::GtEq => ">=",
            BinOp::And => "and",
            BinOp::Or => "or",
            _ => bail!("unsupported arithmetic operator"),
        };
        let text = format!("({operator} {} {})", left.text, right.text);
        let ty = if matches!(op, BinOp::Add | BinOp::Sub) {
            Ty::Int
        } else {
            Ty::Bool
        };
        if ty == Ty::Int {
            self.obligation(
                path,
                &format!("(and (<= (- 9007199254740991) {text}) (<= {text} 9007199254740991))"),
            );
        }
        Ok(Term { text, ty })
    }

    fn eval_branches(
        &mut self,
        branches: &[IfBranch],
        otherwise: &Expr,
        env: &Env,
        expected: Option<&Ty>,
        path: &str,
    ) -> Result<Term> {
        let mut branch_path = path.to_owned();
        let mut values = Vec::new();
        let mut inferred = expected.cloned();
        for branch in branches {
            let condition = self.eval(&branch.condition, env, Some(&Ty::Bool), &branch_path)?;
            let selected_path = format!("(and {branch_path} {})", condition.text);
            let value = self.eval(&branch.body, env, inferred.as_ref(), &selected_path)?;
            inferred = Some(value.ty.clone());
            values.push((condition.text.clone(), value));
            branch_path = format!("(and {branch_path} (not {}))", condition.text);
        }
        let mut result = self.eval(otherwise, env, inferred.as_ref(), &branch_path)?;
        for (condition, branch) in values.into_iter().rev() {
            ensure!(branch.ty == result.ty, "conditional branch type mismatch");
            result.text = format!("(ite {condition} {} {})", branch.text, result.text);
        }
        Ok(result)
    }

    fn eval_object(
        &mut self,
        fields: &[(String, Expr)],
        env: &Env,
        expected: Option<&Ty>,
        path: &str,
    ) -> Result<Term> {
        let ty = expected.context("record literals require an expected record type")?;
        let expected_fields = ty.fields()?;
        ensure!(
            fields.len() == expected_fields.len(),
            "record literal field count mismatch"
        );
        let mut values = Vec::new();
        for (name, field_ty) in expected_fields {
            let expression = fields
                .iter()
                .find(|(field, _)| field == name)
                .context("missing record field")?;
            values.push(self.eval(&expression.1, env, Some(field_ty), path)?.text);
        }
        Ok(Term {
            text: self.smt.constructor(ty, 0, &values),
            ty: ty.clone(),
        })
    }

    fn eval_call(
        &mut self,
        callee: &Expr,
        args: &[Arg],
        env: &Env,
        expected: Option<&Ty>,
        path: &str,
    ) -> Result<Term> {
        let receiver = match &callee.kind {
            ExprKind::Member { object, field }
                if root_bound(object, env) || qualified(object).is_none() =>
            {
                Some((self.eval(object, env, None, path)?, field))
            }
            _ => None,
        };
        if let Some((receiver, method)) = receiver {
            let suffix = format!(".{method}");
            let candidates = self
                .functions
                .iter()
                .filter_map(|(name, function)| {
                    let first = function.params.first()?;
                    (name.ends_with(&suffix)
                        && first.name == "self"
                        && self.param_ty(first, function).ok().as_ref() == Some(&receiver.ty))
                    .then(|| name.clone())
                })
                .collect::<Vec<_>>();
            ensure!(
                candidates.len() == 1,
                "ambiguous or unsupported instance method {method}"
            );
            let name = &candidates[0];
            let function = self.function(name)?;
            let fields = function.params[1..]
                .iter()
                .map(|param| Ok((param.name.clone(), self.param_ty(param, function)?)))
                .collect::<Result<Vec<_>>>()?;
            let mut arguments = vec![receiver];
            arguments.extend(self.arguments(args, &fields, env, path)?);
            self.invoke(name, &arguments, path)
        } else {
            let name = qualified(callee).context("only direct local calls are supported")?;
            ensure!(
                !root_bound(callee, env),
                "higher-order calls are unsupported"
            );
            if self.functions.contains_key(&name) {
                let function = self.function(&name)?;
                let arguments = self.arguments(
                    args,
                    &function
                        .params
                        .iter()
                        .map(|param| Ok((param.name.clone(), self.param_ty(param, function)?)))
                        .collect::<Result<Vec<_>>>()?,
                    env,
                    path,
                )?;
                self.invoke(&name, &arguments, path)
            } else {
                self.construct(&name, args, None, expected, env, path)
            }
        }
    }

    fn eval_arms(
        &mut self,
        subject: &Expr,
        arms: &[MatchArm],
        env: &Env,
        expected: Option<&Ty>,
        path: &str,
    ) -> Result<Term> {
        let subject = self.eval(subject, env, None, path)?;
        let mut remaining = path.to_owned();
        let mut covered = Vec::new();
        let mut values = Vec::new();
        let mut inferred = expected.cloned();
        for arm in arms {
            let mut scope = env.clone();
            let pattern = self.pattern(&arm.pattern, &subject, &mut scope)?;
            let pattern_path = format!("(and {remaining} {pattern})");
            let guard = if let Some(guard) = &arm.guard {
                self.eval(guard, &scope, Some(&Ty::Bool), &pattern_path)?
                    .text
            } else {
                "true".into()
            };
            let condition = format!("(and {pattern} {guard})");
            let selected = format!("(and {remaining} {condition})");
            let value = self.eval(&arm.body, &scope, inferred.as_ref(), &selected)?;
            inferred = Some(value.ty.clone());
            values.push((condition.clone(), value));
            covered.push(condition.clone());
            remaining = format!("(and {remaining} (not {condition}))");
        }
        ensure!(!values.is_empty(), "empty match");
        self.obligation(path, &format!("(or {})", covered.join(" ")));
        let (_, mut result) = values.pop().context("empty match")?;
        for (condition, branch) in values.into_iter().rev() {
            ensure!(result.ty == branch.ty, "match branch type mismatch");
            result.text = format!("(ite {condition} {} {})", branch.text, result.text);
        }
        Ok(result)
    }
    fn arguments(
        &mut self,
        arguments: &[Arg],
        fields: &[(String, Ty)],
        env: &Env,
        path: &str,
    ) -> Result<Vec<Term>> {
        ensure!(
            arguments.len() == fields.len(),
            "constructor or call argument count mismatch"
        );
        let mut values = Vec::new();
        for (index, (name, ty)) in fields.iter().enumerate() {
            let expression = if arguments
                .iter()
                .all(|argument| matches!(argument, Arg::Positional(_)))
            {
                match &arguments[index] {
                    Arg::Positional(expression) => expression,
                    Arg::Named { .. } => unreachable!(),
                }
            } else {
                ensure!(
                    arguments
                        .iter()
                        .all(|argument| matches!(argument, Arg::Named { .. })),
                    "mixed named and positional arguments are unsupported"
                );
                let mut matches = arguments.iter().filter_map(|argument| match argument {
                    Arg::Named { label, value } if label == name => Some(value),
                    _ => None,
                });
                let expression = matches.next().context("missing named argument")?;
                ensure!(matches.next().is_none(), "duplicate named argument");
                expression
            };
            values.push(self.eval(expression, env, Some(ty), path)?);
        }
        Ok(values)
    }
    fn construct(
        &mut self,
        name: &str,
        args: &[Arg],
        spread: Option<&Expr>,
        expected: Option<&Ty>,
        env: &Env,
        path: &str,
    ) -> Result<Term> {
        if self.types.declarations.contains_key(name) {
            let ty = self.types.named(name)?;
            if let Ty::Record(fields) = &ty {
                let mut values = Vec::new();
                let base = spread
                    .map(|expression| self.eval(expression, env, Some(&ty), path))
                    .transpose()?;
                ensure!(
                    args.iter()
                        .all(|argument| matches!(argument, Arg::Named { .. })),
                    "record construction requires named fields"
                );
                ensure!(
                    args.iter().all(|argument| match argument {
                        Arg::Named { label, .. } => fields.iter().any(|(name, _)| name == label),
                        Arg::Positional(_) => false,
                    }),
                    "unknown record field"
                );
                for (field, field_ty) in fields {
                    let mut matches = args.iter().filter_map(|arg| match arg {
                        Arg::Named { label, value } if label == field => Some(value),
                        _ => None,
                    });
                    let value = if let Some(expression) = matches.next() {
                        self.eval(expression, env, Some(field_ty), path)?
                    } else {
                        self.field(base.as_ref().context("missing record field")?, field)?
                    };
                    ensure!(matches.next().is_none(), "duplicate record field");
                    values.push(value.text);
                }
                return Ok(Term {
                    text: self.smt.constructor(&ty, 0, &values),
                    ty,
                });
            }
        }
        ensure!(spread.is_none(), "enum spread is unsupported");
        let variant_name = name.rsplit('.').next().unwrap_or(name);
        let mut candidates = Vec::new();
        if let Some(ty) = expected
            && matches!(ty, Ty::Enum(_, _))
        {
            candidates.push(ty.clone());
        }
        if let Some((owner, _)) = name.rsplit_once('.')
            && self.types.declarations.contains_key(owner)
        {
            candidates.push(self.types.named(owner)?);
        }
        if candidates.is_empty() && variant_name == "Some" && args.len() == 1 {
            let expression = match &args[0] {
                Arg::Positional(expression) => expression,
                Arg::Named { value, .. } => value,
            };
            let value = self.eval(expression, env, None, path)?;
            let ty = Ty::Enum(
                "Option".into(),
                vec![
                    ("None".into(), vec![]),
                    ("Some".into(), vec![("0".into(), value.ty.clone())]),
                ],
            );
            return Ok(Term {
                text: self.smt.constructor(&ty, 1, &[value.text]),
                ty,
            });
        }
        if candidates.is_empty() {
            for declaration in self.types.declarations.values() {
                if let TypeDef::Union(variants) = &declaration.def
                    && variants.iter().any(|variant| variant.name == variant_name)
                {
                    candidates.push(self.types.named(&declaration.name)?);
                }
            }
        }
        candidates.dedup();
        ensure!(
            candidates.len() == 1,
            "ambiguous or unsupported constructor {name}; an explicit type is required"
        );
        let ty = candidates.pop().unwrap();
        let variants = ty.variants()?;
        let (index, (_, fields)) = variants
            .iter()
            .enumerate()
            .find(|(_, (name, _))| name == variant_name)
            .context("unknown enum variant")?;
        let values = self
            .arguments(args, fields, env, path)?
            .into_iter()
            .map(|value| value.text)
            .collect::<Vec<_>>();
        Ok(Term {
            text: self.smt.constructor(&ty, index, &values),
            ty,
        })
    }
    fn pattern(&mut self, pattern: &Pattern, value: &Term, env: &mut Env) -> Result<String> {
        Ok(match &pattern.kind {
            PatternKind::Wildcard => "true".into(),
            PatternKind::Binding(name) => {
                if let Ty::Enum(_, variants) = &value.ty
                    && let Some((index, _)) = variants
                        .iter()
                        .enumerate()
                        .find(|(_, (variant, fields))| variant == name && fields.is_empty())
                {
                    return Ok(self.smt.is_variant(&value.ty, index, &value.text));
                }
                env.insert(name.clone(), value.clone());
                "true".into()
            }
            PatternKind::Literal(LiteralPattern::Bool(boolean)) => {
                ensure!(value.ty == Ty::Bool, "pattern type mismatch");
                format!("(= {} {boolean})", value.text)
            }
            PatternKind::Literal(LiteralPattern::Number(number)) => {
                ensure!(value.ty == Ty::Int, "pattern type mismatch");
                let number = number.parse::<i32>()?;
                format!("(= {} {number})", value.text)
            }
            PatternKind::Record { fields } => {
                let mut terms = Vec::new();
                for (field, pattern) in fields {
                    let selected = self.field(value, field)?;
                    terms.push(self.pattern(pattern, &selected, env)?);
                }
                and(terms)
            }
            PatternKind::Variant { name, fields } => {
                let variants = value.ty.variants()?;
                let name = name.rsplit('.').next().unwrap_or(name);
                let (variant, (_, declared)) = variants
                    .iter()
                    .enumerate()
                    .find(|(_, (variant, _))| variant == name)
                    .context("unknown variant pattern")?;
                let mut terms = vec![self.smt.is_variant(&value.ty, variant, &value.text)];
                let patterns: Vec<(usize, &Pattern)> = match fields {
                    VariantPatternFields::Positional(patterns) => {
                        ensure!(
                            patterns.len() == declared.len(),
                            "variant pattern arity mismatch"
                        );
                        patterns.iter().enumerate().collect()
                    }
                    VariantPatternFields::Named(patterns) => patterns
                        .iter()
                        .map(|(name, pattern)| {
                            let index = declared
                                .iter()
                                .position(|(field, _)| field == name)
                                .context("unknown variant field")?;
                            Ok((index, pattern))
                        })
                        .collect::<Result<_>>()?,
                };
                for (index, pattern) in patterns {
                    let selected = Term {
                        text: self.smt.selector(&value.ty, variant, index, &value.text),
                        ty: declared[index].1.clone(),
                    };
                    terms.push(self.pattern(pattern, &selected, env)?);
                }
                and(terms)
            }
            _ => bail!("unsupported match pattern"),
        })
    }
    pub fn solve(&mut self, result: &Term, prior: Option<&Term>) -> Result<Value> {
        if prior.is_none()
            && self.goals.is_empty()
            && self.entry_goals.is_empty()
            && self.assumptions.is_empty()
        {
            return Ok(no_obligations());
        }
        let result_sort = self.smt.sort(&result.ty);
        writeln!(
            self.declarations,
            "(define-fun output () {result_sort} {})",
            result.text
        )?;
        if let Some(prior) = prior {
            ensure!(prior.ty == result.ty, "baseline output type changed");
            writeln!(
                self.declarations,
                "(define-fun prior () {result_sort} {})",
                prior.text
            )?;
            self.goals.push("(= output prior)".into());
        }
        for domain in &self.domains {
            writeln!(self.declarations, "(assert {domain})")?;
        }
        let assumptions = and(self.assumptions.clone());
        let feasibility = self.smt.query(
            &self.declarations,
            &format!("(assert {assumptions})\n(check-sat)"),
        )?;
        match feasibility.as_slice() {
            [Sexp::Atom(status)] if status == "unsat" => {
                return Ok(
                    json!({"status":"inconsistent","reason":"no inputs satisfy the precondition"}),
                );
            }
            [Sexp::Atom(status)] if status == "sat" => {}
            _ => bail!("solver could not establish feasibility"),
        }
        if self.goals.is_empty() && self.entry_goals.is_empty() {
            return Ok(no_obligations());
        }
        let goal = and(vec![
            and(self.entry_goals.clone()),
            format!("(=> {assumptions} {})", and(self.goals.clone())),
        ]);
        let violation = format!("(assert (not {goal}))\n(check-sat)");
        let answer = self.smt.query(&self.declarations, &violation)?;
        match answer.as_slice() {
            [Sexp::Atom(status)] if status == "unsat" => {
                return Ok(json!({"status":"proved","obligations":self.goals.len()}));
            }
            [Sexp::Atom(status)] if status == "sat" => {}
            _ => bail!("solver did not decide the obligations"),
        }
        let names = self
            .inputs
            .iter()
            .map(|(_, term)| term.text.as_str())
            .chain(std::iter::once("output"))
            .chain(prior.map(|_| "prior"))
            .collect::<Vec<_>>();
        let witness = self.smt.query(
            &self.declarations,
            &format!("{violation}\n(get-value ({}))", names.join(" ")),
        )?;
        ensure!(
            witness.first().and_then(Sexp::atom) == Some("sat"),
            "missing counterexample"
        );
        let entries = witness
            .get(1)
            .and_then(Sexp::list)
            .context("missing witness values")?;
        ensure!(entries.len() == names.len(), "wrong witness value count");
        let values = entries
            .iter()
            .zip(&names)
            .map(|(entry, name)| {
                let pair = entry.list().context("invalid witness entry")?;
                ensure!(
                    pair.len() == 2 && pair[0].atom() == Some(*name),
                    "invalid witness name"
                );
                Ok(&pair[1])
            })
            .collect::<Result<Vec<_>>>()?;
        let mut inputs = serde_json::Map::new();
        for ((name, term), value) in self.inputs.iter().zip(&values) {
            inputs.insert(name.clone(), self.smt.decode(&term.ty, value)?);
        }
        let mut outcome = json!({"status":"counterexample","inputs":inputs,"result":self.smt.decode(&result.ty, values[self.inputs.len()])?});
        if let Some(prior) = prior {
            outcome["baselineResult"] =
                self.smt.decode(&prior.ty, values[self.inputs.len() + 1])?;
        }
        Ok(outcome)
    }
}

fn qualified(expression: &Expr) -> Option<String> {
    match &expression.kind {
        ExprKind::Identifier(name) => Some(name.clone()),
        ExprKind::Member { object, field } => Some(format!("{}.{field}", qualified(object)?)),
        _ => None,
    }
}
fn root_bound(expression: &Expr, env: &Env) -> bool {
    match &expression.kind {
        ExprKind::Identifier(name) => env.contains_key(name),
        ExprKind::Member { object, .. } => root_bound(object, env),
        _ => false,
    }
}
fn needs_context(expression: &Expr) -> bool {
    match &expression.kind {
        ExprKind::Identifier(name) => name == "None",
        ExprKind::Grouped(inner) => needs_context(inner),
        _ => false,
    }
}
