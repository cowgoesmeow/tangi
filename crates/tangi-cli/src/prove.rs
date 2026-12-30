mod engine;
mod smt;
mod types;

use anyhow::{Context, Result, ensure};
use engine::Engine;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use tangi_core::checker::Checker;
use tangi_core::diagnostic::Severity;
use tangi_core::parser::Parser;
use tangi_core::parser::ast::{FunctionDecl, ItemKind, Program};

#[derive(clap::Args)]
pub struct Options {
    /// A standalone Tangi source file
    path: PathBuf,
    /// Function (or property name) to prove; grouped functions use Type.name
    function: String,
    /// Legacy Boolean predicate over the inputs followed by the result
    #[arg(long)]
    ensures: Option<String>,
    /// Legacy Boolean predicate over the inputs (requires --ensures)
    #[arg(long, requires = "ensures")]
    requires: Option<String>,
    /// Preserve the trusted source's signature, clauses and outputs
    #[arg(long)]
    against: Option<PathBuf>,
    /// Print one machine-readable outcome
    #[arg(long)]
    json: bool,
}

#[derive(clap::Args)]
pub struct VerifyOptions {
    /// A standalone Tangi source file
    path: PathBuf,
    /// Print all verification outcomes as one JSON document
    #[arg(long)]
    json: bool,
}

const DOMAIN: &str = "boolean and signed 32-bit integer inputs, finite records/enums/Option; exact safe integer arithmetic; pure acyclic local calls";

fn load(path: &Path) -> Result<(String, Program)> {
    let source = std::fs::read_to_string(path)?;
    let program = Parser::new(&source)
        .parse_program()
        .map_err(|errors| anyhow::anyhow!("invalid source; run tangi check: {errors:?}"))?;
    if let Some(diagnostic) = Checker::new()
        .check(&program)
        .into_iter()
        .find(|diagnostic| diagnostic.severity == Severity::Error)
    {
        anyhow::bail!("{}", diagnostic.message);
    }
    Ok((source, program))
}

impl Options {
    pub fn run(self) -> Result<()> {
        let mut context = Vec::new();
        let outcome = self
            .prepare(&mut context)
            .unwrap_or_else(|error| unsupported(&error));
        if self.json {
            println!(
                "{}",
                json!({"schema":1,"function":self.function,"requires":self.requires,"ensures":self.ensures,"domain":DOMAIN,"against":self.against.as_ref().map(|path| path.to_string_lossy()),"context":context,"outcome":outcome})
            );
        } else {
            print_outcome(&self.function, &outcome);
        }
        ensure!(outcome["status"] == "proved", "no proof established");
        Ok(())
    }
    fn prepare(&self, context: &mut Vec<Value>) -> Result<Value> {
        if let Some(path) = &self.against {
            ensure!(
                !same_file::is_same_file(path, &self.path)?,
                "baseline must be a separate file"
            );
        }
        let (source, program) = load(&self.path)?;
        let mut engine = Engine::new(&program)?;
        for item in &program.items {
            if let ItemKind::Function(function) = &item.kind {
                for (role, selected) in [
                    ("implementation", Some(self.function.as_str())),
                    ("requires", self.requires.as_deref()),
                    ("ensures", self.ensures.as_deref()),
                ] {
                    if selected == Some(function.name.as_str()) {
                        context.push(json!({"role":role,"name":function.name,"line":item.span.line,"source":source.get(item.span.start..item.span.end).context("invalid declaration span")?}));
                    }
                }
            }
        }
        let result = if let Some(ensures) = &self.ensures {
            engine.legacy(&self.function, self.requires.as_deref(), ensures)?
        } else {
            engine.native(&self.function)?
        };
        let mut prior_result = None;
        if let Some(path) = &self.against {
            let (_, prior_program) = load(path).context("cannot check trusted baseline")?;
            let mut prior = Engine::new(&prior_program)?;
            // Resolve both signatures before comparing: number and boolean have
            // different shapes even though both happen to be scalar SMT sorts.
            let current_signature = specification(
                &engine,
                &self.function,
                self.requires.as_deref(),
                self.ensures.as_deref(),
            )?;
            let prior_signature = specification(
                &prior,
                &self.function,
                self.requires.as_deref(),
                self.ensures.as_deref(),
            )
            .context("cannot check trusted baseline")?;
            if current_signature != prior_signature {
                return Ok(
                    json!({"status":"specification_changed","reason":"restore the selected signature and clauses from the trusted baseline"}),
                );
            }
            // Share the datatype registry so symbols in the two bodies use
            // identical sorts, regardless of type declaration order.
            prior.smt = std::mem::take(&mut engine.smt);
            let previous = if let Some(ensures) = &self.ensures {
                prior.legacy(&self.function, self.requires.as_deref(), ensures)?
            } else {
                prior.native(&self.function)?
            };
            ensure!(
                engine
                    .inputs
                    .iter()
                    .map(|(name, term)| (name, &term.ty))
                    .eq(prior.inputs.iter().map(|(name, term)| (name, &term.ty))),
                "baseline input type shape changed"
            );
            if engine.legacy_spec != prior.legacy_spec {
                return Ok(
                    json!({"status":"specification_changed","reason":"restore the trusted predicate semantics"}),
                );
            }
            engine.smt = prior.smt;
            engine.goals.extend(prior.goals);
            engine.entry_goals.extend(prior.entry_goals);
            prior_result = Some(previous);
        }
        Ok(engine
            .solve(&result, prior_result.as_ref())
            .unwrap_or_else(|error| json!({"status":"unknown","reason":format!("{error:#}")})))
    }
}

impl VerifyOptions {
    pub fn run(self) -> Result<()> {
        let outcome = self.prepare().unwrap_or_else(
            |error| json!({"status":"unsupported","reason":format!("{error:#}"),"results":[]}),
        );
        if self.json {
            println!(
                "{}",
                json!({"schema":1,"domain":DOMAIN,"outcome":outcome,"results":outcome["results"]})
            );
        } else {
            if let Some(results) = outcome["results"].as_array() {
                for result in results {
                    print_outcome(
                        result["name"].as_str().unwrap_or("unknown"),
                        &result["outcome"],
                    );
                }
            }
            if let Some(reason) = outcome["reason"].as_str() {
                println!(
                    "{}: {reason}",
                    outcome["status"].as_str().unwrap_or("unknown")
                );
            }
        }
        ensure!(outcome["status"] == "proved", "no proof established");
        Ok(())
    }
    fn prepare(&self) -> Result<Value> {
        let (_, program) = load(&self.path)?;
        let index = Engine::new(&program)?;
        let mut names = index
            .functions
            .keys()
            .chain(index.properties.keys())
            .cloned()
            .collect::<Vec<_>>();
        names.sort();
        ensure!(!names.is_empty(), "file has no verification targets");
        let mut results = Vec::new();
        for name in names {
            let mut engine = Engine::new(&program)?;
            let result = engine.native(&name);
            let outcome = match result {
                Ok(result) => engine.solve(&result, None).unwrap_or_else(
                    |error| json!({"status":"unknown","reason":format!("{error:#}")}),
                ),
                Err(error)
                    if error.to_string()
                        == "function has no postcondition, invariant or caller obligations" =>
                {
                    json!({"status":"not_applicable","reason":"no verification obligations"})
                }
                Err(error) => unsupported(&error),
            };
            results.push(json!({"name":name,"outcome":outcome}));
        }
        let proved = results
            .iter()
            .any(|result| result["outcome"]["status"] == "proved");
        let all = results.iter().all(|result| {
            matches!(
                result["outcome"]["status"].as_str(),
                Some("proved" | "not_applicable")
            )
        });
        Ok(json!({"status":if all && proved { "proved" } else { "unproved" },"results":results}))
    }
}

fn unsupported(error: &anyhow::Error) -> Value {
    json!({"status":"unsupported","reason":format!("{error:#}")})
}
fn print_outcome(name: &str, outcome: &Value) {
    println!(
        "{}: {name}",
        outcome["status"].as_str().unwrap_or("unknown")
    );
    if let Some(reason) = outcome["reason"].as_str() {
        println!("{reason}");
    }
    if let Some(inputs) = outcome.get("inputs") {
        println!("inputs: {inputs}; result: {}", outcome["result"]);
    }
    if let Some(result) = outcome.get("baselineResult") {
        println!("baseline result: {result}");
    }
}

fn canonical(mut value: Value) -> Value {
    fn strip(value: &mut Value) {
        match value {
            Value::Object(object) => {
                for field in ["span", "id", "ty", "target", "default_scope"] {
                    object.remove(field);
                }
                for value in object.values_mut() {
                    strip(value);
                }
            }
            Value::Array(values) => {
                for value in values {
                    strip(value);
                }
            }
            _ => {}
        }
    }
    strip(&mut value);
    value
}

fn specification(
    engine: &Engine<'_>,
    selected: &str,
    _requires: Option<&str>,
    _ensures: Option<&str>,
) -> Result<Value> {
    let signature = |function: &FunctionDecl| -> Result<Value> {
        Ok(
            json!({"exported":function.exported,"internal":function.internal,"async":function.async_fn,"generics":function.type_params,"params":function.params.iter().map(|param| Ok(json!({"name":param.name,"shape":format!("{:?}", engine.param_ty(param, function)?),"default":canonical(serde_json::to_value(&param.default)?),"destructure":param.destructure}))).collect::<Result<Vec<_>>>()?,"result":format!("{:?}", engine.types.resolve(function.return_type.as_ref())?),"contracts":canonical(serde_json::to_value(&function.contracts)?)}),
        )
    };
    fn reference_name(value: &Value) -> Option<String> {
        let kind = value.get("kind")?;
        if let Some(name) = kind.get("Identifier").and_then(Value::as_str) {
            return Some(name.to_owned());
        }
        let member = kind.get("Member")?;
        Some(format!(
            "{}.{}",
            reference_name(&member["object"])?,
            member["field"].as_str()?
        ))
    }
    fn referenced(value: &Value, pending: &mut Vec<String>) {
        if let Some(name) = reference_name(value) {
            pending.push(name);
        }
        if let Some(field) = value
            .get("kind")
            .and_then(|kind| kind.get("Member"))
            .and_then(|member| member["field"].as_str())
        {
            pending.push(format!(".{field}"));
        }
        match value {
            Value::Object(object) => {
                for value in object.values() {
                    referenced(value, pending);
                }
            }
            Value::Array(values) => {
                for value in values {
                    referenced(value, pending);
                }
            }
            _ => {}
        }
    }
    let mut pending = Vec::new();
    let target = if let Some(property) = engine.properties.get(selected) {
        let body = canonical(serde_json::to_value(&property.body)?);
        referenced(&body, &mut pending);
        json!({"params":property.params.iter().map(|param| Ok(json!({"name":param.name,"shape":format!("{:?}", engine.types.resolve(param.type_ann.as_ref())?)}))).collect::<Result<Vec<_>>>()?,"body":body})
    } else {
        let function = engine.function(selected)?;
        for contract in &function.contracts {
            referenced(&serde_json::to_value(&contract.condition)?, &mut pending);
        }
        signature(function)?
    };
    let mut clauses = BTreeMap::new();
    let mut constants = BTreeMap::new();
    let mut visited = HashSet::new();
    while let Some(name) = pending.pop() {
        if !visited.insert(name.clone()) {
            continue;
        }
        if let Some(constant) = engine.constants.get(&name) {
            let value = canonical(serde_json::to_value(constant)?);
            referenced(&value, &mut pending);
            constants.insert(name.clone(), value);
        }
        if !engine.functions.contains_key(&name)
            && let Some((_, method)) = name.rsplit_once('.')
        {
            let suffix = format!(".{method}");
            pending.extend(
                engine
                    .functions
                    .keys()
                    .filter(|candidate| candidate.ends_with(&suffix))
                    .cloned(),
            );
        }
        if let Some(predicate) = engine.functions.get(&name) {
            let body = canonical(serde_json::to_value(&predicate.body)?);
            referenced(&body, &mut pending);
            for contract in &predicate.contracts {
                referenced(&serde_json::to_value(&contract.condition)?, &mut pending);
            }
            clauses.insert(name, json!({"signature":signature(predicate)?,"body":body}));
        }
    }
    Ok(json!({"signature":target,"predicates":clauses,"constants":constants}))
}
