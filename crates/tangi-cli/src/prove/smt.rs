use super::types::Ty;
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::Write as _;
use std::process::{Command, Stdio};

#[derive(Default)]
pub(super) struct Smt {
    sorts: HashMap<Ty, String>,
    pub declarations: String,
}

impl Smt {
    pub fn sort(&mut self, ty: &Ty) -> String {
        match ty {
            Ty::Bool => return "Bool".into(),
            Ty::Int => return "Int".into(),
            _ => {}
        }
        if let Some(sort) = self.sorts.get(ty) {
            return sort.clone();
        }
        let variants = match ty {
            Ty::Record(fields) => vec![(String::new(), fields.clone())],
            Ty::Enum(_, variants) => variants.clone(),
            _ => unreachable!(),
        };
        let field_sorts: Vec<Vec<String>> = variants
            .iter()
            .map(|(_, fields)| fields.iter().map(|(_, ty)| self.sort(ty)).collect())
            .collect();
        let sort = format!("T{}", self.sorts.len());
        self.sorts.insert(ty.clone(), sort.clone());
        let mut declaration = format!("(declare-datatypes () (({sort}");
        for (index, fields) in field_sorts.iter().enumerate() {
            write!(declaration, " ({sort}_c{index}").unwrap();
            for (field, field_sort) in fields.iter().enumerate() {
                write!(declaration, " ({sort}_f{index}_{field} {field_sort})").unwrap();
            }
            declaration.push(')');
        }
        declaration.push_str(")))\n");
        self.declarations.push_str(&declaration);
        sort
    }
    pub fn constructor(&mut self, ty: &Ty, index: usize, args: &[String]) -> String {
        let sort = self.sort(ty);
        if args.is_empty() {
            format!("{sort}_c{index}")
        } else {
            format!("({sort}_c{index} {})", args.join(" "))
        }
    }
    pub fn selector(&mut self, ty: &Ty, variant: usize, field: usize, value: &str) -> String {
        format!("({}_f{variant}_{field} {value})", self.sort(ty))
    }
    pub fn is_variant(&mut self, ty: &Ty, variant: usize, value: &str) -> String {
        format!("((_ is {}_c{variant}) {value})", self.sort(ty))
    }
    pub fn domain(&mut self, ty: &Ty, value: &str) -> String {
        match ty {
            Ty::Bool => "true".into(),
            Ty::Int => format!("(and (<= (- 2147483648) {value}) (<= {value} 2147483647))"),
            Ty::Record(fields) => and(fields
                .iter()
                .enumerate()
                .map(|(index, (_, field))| {
                    let selected = self.selector(ty, 0, index, value);
                    self.domain(field, &selected)
                })
                .collect()),
            Ty::Enum(_, variants) => and(variants
                .iter()
                .enumerate()
                .map(|(variant, (_, fields))| {
                    let guard = self.is_variant(ty, variant, value);
                    let constraints = and(fields
                        .iter()
                        .enumerate()
                        .map(|(index, (_, field))| {
                            let selected = self.selector(ty, variant, index, value);
                            self.domain(field, &selected)
                        })
                        .collect());
                    format!("(=> {guard} {constraints})")
                })
                .collect()),
        }
    }
    pub fn query(&self, declarations: &str, suffix: &str) -> Result<Vec<Sexp>> {
        let mut child = Command::new("z3")
            .args(["-in", "-smt2", "-T:5"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .context("cannot run z3; install Z3 and put it on PATH")?;
        let mut input = child.stdin.take().context("missing solver input")?;
        let sent = write!(
            input,
            "(set-option :produce-models true)\n{}{}{}\n",
            self.declarations, declarations, suffix
        );
        drop(input);
        let answer = child.wait_with_output()?;
        sent?;
        ensure!(
            answer.status.success(),
            "solver rejected the query: {}",
            String::from_utf8_lossy(&answer.stderr)
        );
        let text = String::from_utf8(answer.stdout)?;
        let parsed = parse(&text)?;
        ensure!(!parsed.iter().any(|entry| matches!(entry, Sexp::List(items) if matches!(items.first(), Some(Sexp::Atom(atom)) if atom == "error"))), "solver rejected the query: {text}");
        Ok(parsed)
    }
    pub fn decode(&mut self, ty: &Ty, expression: &Sexp) -> Result<Value> {
        if matches!(
            expression
                .list()
                .and_then(|parts| parts.first())
                .and_then(Sexp::atom),
            Some("let")
        ) {
            return self.decode(ty, &expand_lets(expression, &HashMap::new(), &mut 16384)?);
        }
        match ty {
            Ty::Bool => match expression.atom() {
                Some("true") => Ok(json!(true)),
                Some("false") => Ok(json!(false)),
                _ => bail!("invalid Boolean witness"),
            },
            Ty::Int => {
                if let Some(atom) = expression.atom() {
                    return Ok(json!(atom.parse::<i64>()?));
                }
                let parts = expression.list().context("invalid integer witness")?;
                ensure!(
                    parts.len() == 2 && parts[0].atom() == Some("-"),
                    "invalid negative integer witness"
                );
                Ok(json!(
                    parts[1]
                        .atom()
                        .context("invalid integer")?
                        .parse::<i64>()?
                        .checked_neg()
                        .context("integer out of range")?
                ))
            }
            Ty::Record(fields) => {
                let parts = expression
                    .list()
                    .map(|parts| parts.to_vec())
                    .unwrap_or_else(|| vec![expression.clone()]);
                ensure!(
                    parts.first().and_then(Sexp::atom)
                        == Some(format!("{}_c0", self.sort(ty)).as_str())
                        && parts.len() == fields.len() + 1,
                    "invalid record witness"
                );
                let mut value = serde_json::Map::new();
                for ((name, ty), value_expr) in fields.iter().zip(&parts[1..]) {
                    value.insert(name.clone(), self.decode(ty, value_expr)?);
                }
                Ok(Value::Object(value))
            }
            Ty::Enum(_, variants) => {
                let parts = expression
                    .list()
                    .map(|parts| parts.to_vec())
                    .unwrap_or_else(|| vec![expression.clone()]);
                let constructor = parts
                    .first()
                    .and_then(Sexp::atom)
                    .context("invalid enum witness")?;
                let prefix = format!("{}_c", self.sort(ty));
                let index = constructor
                    .strip_prefix(&prefix)
                    .context("invalid enum constructor")?
                    .parse::<usize>()?;
                let (name, fields) = variants.get(index).context("invalid enum variant")?;
                ensure!(parts.len() == fields.len() + 1, "invalid enum payload");
                let mut payload = serde_json::Map::new();
                for ((name, ty), value_expr) in fields.iter().zip(&parts[1..]) {
                    payload.insert(name.clone(), self.decode(ty, value_expr)?);
                }
                Ok(json!({"variant":name,"fields":payload}))
            }
        }
    }
}

pub(super) fn and(terms: Vec<String>) -> String {
    match terms.len() {
        0 => "true".into(),
        1 => terms.into_iter().next().unwrap(),
        _ => format!("(and {})", terms.join(" ")),
    }
}

#[derive(Clone, Debug)]
pub(super) enum Sexp {
    Atom(String),
    List(Vec<Sexp>),
}
impl Sexp {
    pub fn atom(&self) -> Option<&str> {
        match self {
            Self::Atom(atom) => Some(atom),
            Self::List(_) => None,
        }
    }
    pub fn list(&self) -> Option<&[Sexp]> {
        match self {
            Self::List(parts) => Some(parts),
            Self::Atom(_) => None,
        }
    }
}
fn expand_lets(
    expression: &Sexp,
    env: &HashMap<String, Sexp>,
    remaining: &mut usize,
) -> Result<Sexp> {
    ensure!(*remaining > 0, "solver witness exceeds the expansion limit");
    *remaining -= 1;
    match expression {
        Sexp::Atom(atom) => Ok(env.get(atom).cloned().unwrap_or_else(|| expression.clone())),
        Sexp::List(parts) if parts.first().and_then(Sexp::atom) == Some("let") => {
            ensure!(parts.len() == 3, "malformed solver let");
            let bindings = parts[1].list().context("malformed solver bindings")?;
            let mut scope = env.clone();
            for binding in bindings {
                let pair = binding.list().context("malformed solver binding")?;
                ensure!(pair.len() == 2, "malformed solver binding pair");
                let name = pair[0].atom().context("malformed solver binding name")?;
                // SMT-LIB let bindings are simultaneous, not sequential.
                scope.insert(name.to_owned(), expand_lets(&pair[1], env, remaining)?);
            }
            expand_lets(&parts[2], &scope, remaining)
        }
        Sexp::List(parts) => Ok(Sexp::List(
            parts
                .iter()
                .map(|part| expand_lets(part, env, remaining))
                .collect::<Result<_>>()?,
        )),
    }
}

fn parse(source: &str) -> Result<Vec<Sexp>> {
    let mut tokens = source
        .replace('(', " ( ")
        .replace(')', " ) ")
        .split_whitespace()
        .map(str::to_owned)
        .collect::<Vec<_>>()
        .into_iter()
        .peekable();
    fn one(tokens: &mut std::iter::Peekable<std::vec::IntoIter<String>>) -> Result<Sexp> {
        match tokens.next().context("incomplete solver output")?.as_str() {
            "(" => {
                let mut values = Vec::new();
                while tokens.peek().map(String::as_str) != Some(")") {
                    values.push(one(tokens)?);
                }
                tokens.next();
                Ok(Sexp::List(values))
            }
            ")" => bail!("unexpected closing parenthesis"),
            atom => Ok(Sexp::Atom(atom.to_owned())),
        }
    }
    let mut values = Vec::new();
    while tokens.peek().is_some() {
        values.push(one(&mut tokens)?);
    }
    Ok(values)
}
