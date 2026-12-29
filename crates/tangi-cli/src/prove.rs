use std::fmt::Write as _;
use std::io::Write as _;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use tangi_core::checker::Checker;
use tangi_core::diagnostic::Severity;
use tangi_core::parser::Parser;
use tangi_core::parser::ast::{
    BinOp, Expr, ExprKind, FunctionDecl, ItemKind, TypeExpr, TypeExprKind, UnaryOp,
};

#[derive(clap::Args)]
pub struct Options {
    /// A standalone Tangi file containing only function declarations
    path: PathBuf,
    /// Implementation to check
    function: String,
    /// Boolean predicate over the same inputs followed by the result
    #[arg(long)]
    ensures: String,
    /// Optional Boolean predicate over the same inputs
    #[arg(long)]
    requires: Option<String>,
    /// Also preserve the specification and outputs of this trusted source file
    #[arg(long)]
    against: Option<PathBuf>,
    /// Print one machine-readable outcome
    #[arg(long)]
    json: bool,
}

const DOMAIN: &str = "boolean and signed 32-bit integer inputs; exact safe integer arithmetic";

impl Options {
    pub fn run(self) -> Result<()> {
        let mut context = Vec::new();
        let outcome = self.prepare(&self.path, &mut context).and_then(|mut plan| {
            if let Some(path) = &self.against {
                ensure!(!same_file::is_same_file(path, &self.path)?, "baseline must be a separate file");
                let prior = self.prepare(path, &mut Vec::new()).context("cannot check trusted baseline")?;
                if plan.declarations != prior.declarations || plan.names != prior.names || plan.visibility != prior.visibility || plan.result != prior.result || plan.goal != prior.goal {
                    return Ok(json!({"status":"specification_changed", "reason":"restore the selected signature and predicates from the trusted baseline"}));
                }
                writeln!(plan.declarations, "(define-fun prior () {} {})", prior.result, prior.body)?;
                plan.goal = format!("(and {} (= output prior))", plan.goal);
            }
            writeln!(plan.declarations, "(define-fun output () {} {})", plan.result, plan.body)?;
            Ok(plan.solve(self.against.is_some()).unwrap_or_else(|error| json!({"status":"unknown", "reason":error.to_string()})))
        }).unwrap_or_else(|error| json!({"status":"unsupported", "reason":format!("{error:#}")}));
        if self.json {
            let report = json!({"schema":1, "function":self.function, "requires":self.requires, "ensures":self.ensures, "domain":DOMAIN, "against":self.against.as_ref().map(|p| p.to_string_lossy()), "context":context, "outcome":outcome});
            println!("{report}");
        } else {
            println!(
                "{}: {} under {} ensures {} ({DOMAIN})",
                outcome["status"].as_str().unwrap_or("unknown"),
                self.function,
                self.requires.as_deref().unwrap_or("true"),
                self.ensures
            );
            if let Some(path) = &self.against {
                println!("comparison baseline: {}", path.display());
            }
            if let Some(reason) = outcome["reason"].as_str() {
                println!("{reason}");
            }
            if let Some(inputs) = outcome.get("inputs") {
                println!("inputs: {inputs}; result: {}", outcome["result"]);
                if let Some(prior) = outcome.get("baselineResult") {
                    println!("baseline result: {prior}");
                }
            }
        }
        ensure!(outcome["status"] == "proved", "no proof established");
        Ok(())
    }

    fn prepare(&self, path: &std::path::Path, context: &mut Vec<Value>) -> Result<Plan> {
        let source = std::fs::read_to_string(path)?;
        let program = Parser::new(&source)
            .parse_program()
            .map_err(|_| anyhow::anyhow!("invalid source; run tangi check"))?;
        let mut functions = std::collections::HashMap::new();
        for item in &program.items {
            let ItemKind::Function(f) = &item.kind else {
                bail!("expected a standalone file of functions")
            };
            if self.json && path == self.path {
                for (role, selected) in [
                    ("implementation", Some(&self.function)),
                    ("requires", self.requires.as_ref()),
                    ("ensures", Some(&self.ensures)),
                ] {
                    if selected == Some(&f.name) {
                        context.push(json!({"role":role,"name":f.name,"line":item.span.line,"source":source.get(item.span.start..item.span.end).context("invalid declaration span")?}));
                    }
                }
            }
            ensure!(
                functions.insert(f.name.as_str(), f).is_none(),
                "duplicate function {}",
                f.name
            );
        }
        if let Some(d) = Checker::new()
            .check(&program)
            .into_iter()
            .find(|d| d.severity == Severity::Error)
        {
            bail!("{}", d.message);
        }
        let get = |name: &str| {
            functions
                .get(name)
                .copied()
                .with_context(|| format!("missing function {name}"))
        };
        let implementation = get(&self.function)?;
        ensure!(
            !implementation.params.is_empty(),
            "expected at least one input"
        );
        let mut plan = Plan {
            declarations: String::from("(set-logic QF_LIA)\n"),
            names: Vec::new(),
            goal: String::new(),
            visibility: (implementation.exported, implementation.internal),
            result: sort(implementation.return_type.as_ref())?,
            body: String::new(),
        };
        let mut args = Vec::new();
        for (i, p) in implementation.params.iter().enumerate() {
            let sort = sort(p.type_ann.as_ref())?;
            let symbol = format!("p{i}");
            writeln!(plan.declarations, "(declare-const {symbol} {sort})")?;
            if sort == "Int" {
                writeln!(
                    plan.declarations,
                    "(assert (and (<= (- 2147483648) {symbol}) (<= {symbol} 2147483647)))"
                )?;
            }
            args.push((symbol, sort));
            plan.names.push(p.name.clone());
        }
        if let Some(name) = &self.requires {
            let predicate = translate(get(name)?, &args, "Bool")?;
            writeln!(plan.declarations, "(assert {predicate})")?;
        }
        plan.body = translate(implementation, &args, plan.result)?;
        args.push(("output".into(), plan.result));
        plan.goal = translate(get(&self.ensures)?, &args, "Bool")?;
        Ok(plan)
    }
}

fn sort(ty: Option<&TypeExpr>) -> Result<&'static str> {
    if let Some(TypeExprKind::Named {
        name,
        type_args,
        bounds,
    }) = ty.map(|t| &t.kind)
        && type_args.is_empty()
        && bounds.is_empty()
    {
        match name.as_str() {
            "number" => return Ok("Int"),
            "boolean" => return Ok("Bool"),
            _ => {}
        }
    }
    bail!("explicit number or boolean annotations required")
}

fn translate(f: &FunctionDecl, args: &[(String, &str)], expected: &str) -> Result<String> {
    ensure!(
        !f.async_fn
            && f.type_params.is_empty()
            && f.params.len() == args.len()
            && sort(f.return_type.as_ref())? == expected,
        "unsupported signature for {}",
        f.name
    );
    let mut bindings = std::collections::HashMap::new();
    for (p, (symbol, expected)) in f.params.iter().zip(args) {
        ensure!(
            p.default.is_none()
                && p.destructure.is_none()
                && sort(p.type_ann.as_ref())? == *expected
                && bindings.insert(p.name.as_str(), symbol.as_str()).is_none(),
            "invalid parameter {} in {}",
            p.name,
            f.name
        );
    }
    // Each leaf has magnitude <= 2^31. Addition/subtraction cannot exceed
    // the sum of leaf magnitudes, even after substituting the result.
    let mut remaining = 1024;
    term(&f.body, &bindings, &mut remaining).with_context(|| format!("{}: expected one pure expression over inputs, i32 constants, +/- , comparisons, Boolean operators or if", f.name))
}

fn term(
    expr: &Expr,
    bindings: &std::collections::HashMap<&str, &str>,
    remaining: &mut usize,
) -> Result<String> {
    ensure!(*remaining > 0, "proof expression too large");
    *remaining -= 1;
    let mut emit = |part: &Expr| term(part, bindings, remaining);
    Ok(match &expr.kind {
        ExprKind::Bool(b) => b.to_string(),
        ExprKind::Number(n)
            if n.bytes().all(|b| b.is_ascii_digit()) && (!n.starts_with('0') || n == "0") =>
        {
            n.parse::<i32>()?.to_string()
        }
        ExprKind::Identifier(name) => bindings
            .get(name.as_str())
            .context("unknown input")?
            .to_string(),
        ExprKind::Grouped(inner) => emit(inner)?,
        ExprKind::Block(items) if items.len() == 1 => {
            let ItemKind::Expr(inner) = &items[0].kind else {
                bail!("not an expression")
            };
            emit(inner)?
        }
        ExprKind::Unary { op, operand } => {
            let op = match op {
                UnaryOp::Neg => "-",
                UnaryOp::Not => "not",
            };
            format!("({op} {})", emit(operand)?)
        }
        ExprKind::Binary { left, op, right } => {
            let op = match op {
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
                _ => bail!("unsupported arithmetic"),
            };
            format!("({op} {} {})", emit(left)?, emit(right)?)
        }
        ExprKind::If {
            branches,
            otherwise,
        } => {
            let mut out = String::new();
            for branch in branches {
                write!(
                    out,
                    "(ite {} {} ",
                    emit(&branch.condition)?,
                    emit(&branch.body)?
                )?;
            }
            out.push_str(&emit(otherwise)?);
            out.extend(std::iter::repeat_n(')', branches.len()));
            out
        }
        _ => bail!("unsupported expression"),
    })
}

struct Plan {
    declarations: String,
    names: Vec<String>,
    goal: String,
    visibility: (bool, bool),
    result: &'static str,
    body: String,
}

impl Plan {
    fn query(&self, suffix: &str) -> Result<String> {
        let mut child = Command::new("z3")
            .args(["-in", "-smt2", "-T:5"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .context("cannot run z3; install Z3 and put it on PATH")?;
        let mut input = child.stdin.take().context("missing solver input")?;
        let sent = writeln!(input, "{}{suffix}", self.declarations);
        drop(input);
        let answer = child.wait_with_output()?;
        sent?;
        ensure!(answer.status.success(), "solver rejected the query");
        Ok(String::from_utf8(answer.stdout)?.trim().to_owned())
    }

    fn solve(&self, compare: bool) -> Result<Value> {
        match self.query("(check-sat)")?.as_str() {
            "unsat" => {
                return Ok(
                    json!({"status":"inconsistent", "reason":"no inputs satisfy the precondition"}),
                );
            }
            "sat" => {}
            _ => bail!("solver could not establish feasibility"),
        }
        let violation = format!("(assert (not {}))\n(check-sat)", self.goal);
        match self.query(&violation)?.as_str() {
            "unsat" => return Ok(json!({"status":"proved"})),
            "sat" => {}
            _ => bail!("solver did not decide the postcondition"),
        }
        let mut witness = violation;
        for i in 0..self.names.len() {
            write!(witness, "\n(get-value (p{i}))")?;
        }
        witness.push_str("\n(get-value (output))");
        if compare {
            witness.push_str("\n(get-value (prior))");
        }
        let answer = self.query(&witness)?;
        let mut lines = answer.lines();
        ensure!(lines.next() == Some("sat"), "missing witness");
        let mut inputs = serde_json::Map::new();
        for (i, name) in self.names.iter().enumerate() {
            inputs.insert(name.clone(), value(lines.next(), &format!("p{i}"))?);
        }
        let result = value(lines.next(), "output")?;
        let mut outcome = json!({"status":"counterexample", "inputs":inputs, "result":result});
        if compare {
            outcome["baselineResult"] = value(lines.next(), "prior")?;
        }
        ensure!(lines.next().is_none(), "unexpected solver output");
        Ok(outcome)
    }
}

fn value(line: Option<&str>, symbol: &str) -> Result<Value> {
    let raw = line
        .and_then(|s| s.strip_prefix(&format!("(({symbol} ")))
        .and_then(|s| s.strip_suffix("))"))
        .context("malformed solver witness")?;
    match raw {
        "true" | "false" => Ok(json!(raw == "true")),
        _ => {
            if let Some(n) = raw.strip_prefix("(- ").and_then(|s| s.strip_suffix(')')) {
                Ok(json!(
                    n.parse::<i64>()?
                        .checked_neg()
                        .context("integer out of range")?
                ))
            } else {
                Ok(json!(raw.parse::<i64>()?))
            }
        }
    }
}
