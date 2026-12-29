//! Two bounded checker slices. No candidate can see the fixture's expected result.
use std::collections::HashMap;
use std::path::Path;
use std::time::Instant;

use anyhow::{Context, Result, ensure};
use tangi_core::checker::{Checker, Type, lower_to_typed};
use tangi_core::codegen::Codegen;
use tangi_core::diagnostic::Severity;
use tangi_core::interop::{DtsExport, FunctionParam, TsType, parse_dts_exports};
use tangi_core::parser::Parser;
use tangi_core::parser::ast::{ExprKind, ItemKind, Program, TypeExprKind};
use tangi_core::resolve::ResolvedImports;
use tangi_core::walk::walk_program_mut;
use serde_json::{Value, json};

use crate::corpus::CASES;
use crate::session::{Client, Mode};

#[derive(Default)]
struct Outcome {
    errors: Vec<(String, usize, usize)>,
    queries: usize,
    policy_pass: bool,
    result: String,
}

// A fresh snapshot keeps the experiments independent even when an invalid edit
// leaves the program uncheckable. No ID or compiler object escapes this scope.
struct Probe<'a> {
    client: &'a mut Client,
    snapshot: u64,
    project: u64,
    file: &'a Path,
    queries: usize,
}

impl Probe<'_> {
    fn ask(&mut self, method: &str, mut params: Value) -> Result<Value> {
        params["snapshot"] = json!(self.snapshot);
        params["project"] = json!(self.project);
        self.queries += 1;
        self.client.call(method, params)
    }

    fn at(&mut self, code: &str, offset: usize) -> Result<Value> {
        self.ask(
            "getTypeAtPosition",
            json!({"file":self.file,"position":code[..offset].encode_utf16().count()}),
        )
    }

    fn return_type(&mut self, code: &str) -> Result<Value> {
        let pos = code
            .find("function probe(")
            .context("probe function not emitted")?
            + "function ".len();
        let ty = self.at(code, pos)?;
        let signatures = self.ask("getSignaturesOfType", json!({"type":ty["id"],"kind":0}))?;
        self.ask(
            "getReturnTypeOfSignature",
            json!({"objectId":signatures[0]["id"]}),
        )
    }
}

fn with_probe(
    client: &mut Client,
    root: &Path,
    code: &str,
    out: &mut Outcome,
    check: impl FnOnce(&mut Probe, &mut Outcome) -> Result<()>,
) -> Result<()> {
    let file = root.join("probe.ts");
    let open = client.call("createSnapshot",json!({"openProjects":[root.join("tsconfig.json")],"fileSystem":{"kind":"layer","files":{(file.to_str().context("project path")?): code}}}))?;
    let mut probe = Probe {
        client,
        file: &file,
        snapshot: open["snapshot"].as_u64().context("snapshot")?,
        project: open["projects"][0]["handle"].as_u64().context("project")?,
        queries: 0,
    };
    let result = check(&mut probe, out);
    out.queries += probe.queries + 2;
    probe.client.release(probe.snapshot)?;
    result
}

fn lower(program: Program, out: &mut Outcome) -> Result<String> {
    // Deliberately withhold the native inference map from candidate B. Existing
    // desugaring and name-directed emission are shared, not a second parser.
    let tree = lower_to_typed(
        program,
        &Default::default(),
        &Default::default(),
        &Default::default(),
        &Default::default(),
    );
    let output = Codegen::new().generate(&tree);
    for d in output
        .diagnostics
        .into_iter()
        .filter(|d| d.severity == Severity::Error)
    {
        out.errors.push((
            d.code.context("uncoded lowering error")?,
            d.span.start,
            d.span.end,
        ));
    }
    Ok(output.code)
}

fn primitive(ty: &Value) -> Option<TsType> {
    let name = match ty["flags"].as_u64()? {
        32 | 1024 => "string",
        64 | 2048 => "number",
        256 | 4096 => "boolean",
        _ => return None,
    };
    Some(TsType::Primitive(name.into()))
}

// Instantiate the imported higher-order signature at its use site, not from
// the printed declaration. This slice accepts one unary callback per module.
fn contextualize(
    client: &mut Client,
    root: &Path,
    source: &str,
    program: &Program,
    exports: &mut [DtsExport],
    out: &mut Outcome,
) -> Result<()> {
    let mut unannotated = program.clone();
    let mut callback = None;
    for item in &mut unannotated.items {
        if let ItemKind::Function(f) = &mut item.kind
            && f.name == "probe"
        {
            f.return_type = None;
        }
    }
    walk_program_mut(&mut unannotated, &mut |e| {
        if let ExprKind::Arrow { params, .. } = &e.kind
            && let [p] = params.as_slice()
        {
            callback = Some((p.name.clone(), p.span));
        }
    });
    let Some((param, span)) = callback else {
        // For zero-argument imports, capture the *raw* result, before Tangi's
        // nullable conversion or its untrusted-call Result wrapping.
        let spec = program
            .items
            .iter()
            .find_map(|i| match &i.kind {
                ItemKind::Import(d) if d.source == "foreign" => d.specifiers.first(),
                _ => None,
            })
            .context("missing foreign specifier")?;
        let name = &spec.name;
        let code = format!("import {{ {name} }} from 'foreign';\nconst raw = {name}();");
        return with_probe(client, root, &code, out, |p, _| {
            let raw = p.at(&code, code.find("raw =").context("raw binding")?)?;
            let result = match raw["flags"].as_u64() {
                Some(134217728) => {
                    let parts = p.ask("getTypesOfType", json!({"objectId":raw["id"]}))?;
                    let members = parts
                        .as_array()
                        .context("missing union members")?
                        .iter()
                        .map(|t| {
                            if t["flags"] == 8 {
                                Ok(TsType::Null)
                            } else {
                                primitive(t).context("unsupported union member")
                            }
                        })
                        .collect::<Result<Vec<_>>>()?;
                    TsType::Union(members)
                }
                Some(1048576) => {
                    let args = p.ask("getTypeArguments", json!({"type":raw["id"]}))?;
                    ensure!(
                        args.as_array().is_some_and(|a| a.len() == 1),
                        "expected Promise<T>: {raw}"
                    );
                    let awaited = p.ask("getAwaitedType", json!({"type":raw["id"]}))?;
                    ensure!(awaited["id"] == args[0]["id"], "expected thenable");
                    TsType::Generic {
                        name: "Promise".into(),
                        args: vec![primitive(&awaited).context("unsupported awaited result")?],
                    }
                }
                _ => anyhow::bail!("unsupported foreign result: {raw}"),
            };
            let export = exports
                .iter_mut()
                .find(|e| &e.name == name)
                .context("unknown import")?;
            export.ts_type = TsType::Function {
                params: vec![],
                return_type: Box::new(result),
            };
            Ok(())
        });
    };
    let code = lower(unannotated, out)?;
    with_probe(client, root, &code, out, |p, out| {
        let ds = p.ask("getSemanticDiagnostics", json!({}))?;
        if !ds.is_null() {
            for d in ds.as_array().context("callback diagnostics")? {
                ensure!(d["fileName"] == json!(p.file), "dependency failure: {d}");
                let (start, end) = origin(source, program, &code, d)?;
                out.errors.push((format!("TS{}", d["code"]), start, end));
            }
        }
        let arrow = code.find("=>").context("callback not emitted")?;
        let position = code[..arrow].rfind(&param).context("callback parameter")?;
        let argument = p.at(&code, position)?;
        let result = p.return_type(&code)?;
        let (Some(input), Some(output)) = (primitive(&argument), primitive(&result)) else {
            if !out.errors.is_empty() {
                return Ok(());
            }
            out.errors
                .push(("unsupported-foreign-type".into(), span.start, span.end));
            return Ok(());
        };
        let required = |ty| FunctionParam {
            ty,
            optional: false,
        };
        let callback = TsType::Function {
            params: vec![required(input.clone())],
            return_type: Box::new(output.clone()),
        };
        let export = exports
            .iter_mut()
            .find(|e| e.name == "mapOne")
            .context("missing callback export")?;
        export.ts_type = TsType::Function {
            params: vec![required(input), required(callback)],
            return_type: Box::new(output),
        };
        Ok(())
    })
}

fn native(
    program: &Program,
    exports: &[DtsExport],
    out: &mut Outcome,
    policy_only: bool,
) -> Result<()> {
    let mut modules = HashMap::new();
    for item in &program.items {
        if let ItemKind::Import(import) = &item.kind
            && import.source.starts_with("./nominal-")
        {
            let module = Parser::parse("export struct Item { value: number }")
                .map_err(|e| anyhow::anyhow!("{e:?}"))?;
            let mut resolved = ResolvedImports::default();
            for item in module.items {
                if let ItemKind::TypeDecl(decl) = item.kind {
                    resolved.type_decls.push(decl);
                }
            }
            modules.insert(import.source.clone(), resolved);
        }
    }
    let dts = if exports.is_empty() {
        HashMap::new()
    } else {
        HashMap::from([("foreign".into(), exports.to_vec())])
    };
    let checker = Checker::with_all_imports(modules, dts);
    let (diagnostics, types, _, _) = checker.check_full(program);
    for d in diagnostics
        .into_iter()
        .filter(|d| d.severity == Severity::Error)
    {
        let code = d.code.context("uncoded native error")?;
        if !policy_only
            || matches!(
                code.as_str(),
                "E003"
                    | "E004"
                    | "E005"
                    | "E006"
                    | "E007"
                    | "E014"
                    | "E017"
                    | "E022"
                    | "E023"
                    | "E026"
                    | "E041"
                    | "E048"
                    | "E053"
                    | "E055"
                    | "E056"
                    | "E057"
            )
        {
            out.errors.push((code, d.span.start, d.span.end));
        }
    }
    if !policy_only {
        let body = program
            .items
            .iter()
            .find_map(|i| match &i.kind {
                ItemKind::Function(f) if f.name == "probe" => Some(&f.body),
                _ => None,
            })
            .context("missing probe")?;
        if let Some(ty) = types.get(&body.id) {
            out.result = ty.to_string();
            if matches!(ty.resolved(), Type::Unknown | Type::Error) && out.errors.is_empty() {
                out.errors
                    .push(("unresolved".into(), body.span.start, body.span.end));
            }
        } else if out.errors.is_empty() {
            anyhow::bail!("no inferred body type")
        }
    }
    Ok(())
}

// Map exact copied lexemes only when unambiguous. For synthesized return
// statements retain the original function body as a coarse origin.
fn origin(source: &str, program: &Program, code: &str, d: &Value) -> Result<(usize, usize)> {
    let offset = |key: &str| -> Result<usize> {
        let units = d[key].as_u64().context("diagnostic offset")? as usize;
        let mut pos = 0;
        for (byte, ch) in code.char_indices() {
            if pos == units {
                return Ok(byte);
            }
            pos += ch.len_utf16();
        }
        ensure!(pos == units, "outside generated file");
        Ok(code.len())
    };
    let start = offset("pos")?;
    let text = &code[start..offset("end")?];
    let mut region = None;
    for item in &program.items {
        if let ItemKind::Function(f) = &item.kind
            && let Some(at) = code.find(&format!("function {}", f.name))
            && at <= start
            && region.is_none_or(|(prev, _)| prev < at)
        {
            region = Some((at, f.body.span));
        }
    }
    let Some((_, span)) = region else {
        // Generated impl helpers precede the probe; trace their method names
        // back to the corresponding declaration, not the call site.
        let item = program.items.iter().find(|i| matches!(&i.kind,ItemKind::ForBlock(b) if b.functions.iter().any(|f|text.ends_with(&f.name))))
            .context("unmapped generated diagnostic")?;
        return Ok((item.span.start, item.span.end));
    };
    let body = &source[span.start..span.end];
    if !text.is_empty()
        && let Some(at) = body.find(text)
        && body.rfind(text) == Some(at)
    {
        return Ok((span.start + at, span.start + at + text.len()));
    }
    Ok((span.start, span.end))
}

// Two deliberately narrow Tangi checks which structural assignability cannot
// supply: identity of a directly returned imported parameter, and ambiguity
// of a bare piped method on a parameter with a written receiver type.
fn restrictions(program: &Program, out: &mut Outcome) {
    let mut identities = HashMap::new();
    let mut methods = HashMap::new();
    for item in &program.items {
        match &item.kind {
            ItemKind::Import(import) if import.source.starts_with("./nominal-") => {
                for spec in &import.specifiers {
                    identities.insert(
                        spec.alias.as_ref().unwrap_or(&spec.name),
                        (&import.source, &spec.name),
                    );
                }
            }
            ItemKind::ForBlock(block) if block.trait_name.is_some() => {
                if let TypeExprKind::Named { name, .. } = &block.type_name.kind {
                    for f in &block.functions {
                        *methods.entry((name, &f.name)).or_insert(0) += 1;
                    }
                }
            }
            _ => {}
        }
    }
    for item in &program.items {
        let ItemKind::Function(f) = &item.kind else {
            continue;
        };
        let ExprKind::Block(items) = &f.body.kind else {
            continue;
        };
        let Some(ItemKind::Expr(tail)) = items.last().map(|i| &i.kind) else {
            continue;
        };
        let parameter = |id: &str| {
            f.params
                .iter()
                .find(|p| p.name == id)
                .and_then(|p| p.type_ann.as_ref())
                .and_then(|t| match &t.kind {
                    TypeExprKind::Named { name, .. } => Some(name),
                    _ => None,
                })
        };
        match &tail.kind {
            ExprKind::Call { callee, .. } => {
                if let ExprKind::Member { object, field } = &callee.kind
                    && let ExprKind::Identifier(id) = &object.kind
                    && parameter(id).is_some_and(|t| t == "Array")
                    && matches!(
                        field.as_str(),
                        "push" | "pop" | "splice" | "shift" | "unshift"
                    )
                {
                    out.errors
                        .push(("immutable-array".into(), callee.span.start, callee.span.end));
                }
            }
            ExprKind::Identifier(id) => {
                if let Some(TypeExprKind::Named { name, .. }) =
                    f.return_type.as_ref().map(|t| &t.kind)
                    && let Some(expected) = identities.get(name)
                    && let Some(actual) = parameter(id).and_then(|ty| identities.get(ty))
                    && expected != actual
                {
                    out.errors
                        .push(("nominal-mismatch".into(), tail.span.start, tail.span.end));
                }
            }
            ExprKind::Pipe { left, right } => {
                if let (ExprKind::Identifier(id), ExprKind::Identifier(method)) =
                    (&left.kind, &right.kind)
                    && let Some(receiver) = parameter(id)
                    && methods.get(&(receiver, method)).is_some_and(|n| *n > 1)
                {
                    out.errors
                        .push(("ambiguous-trait".into(), right.span.start, right.span.end));
                }
            }
            _ => {}
        }
    }
}

fn candidate(
    client: &mut Client,
    root: &Path,
    source: &str,
    program: &Program,
    exports: &[DtsExport],
    backed: bool,
) -> Result<Outcome> {
    let mut out = Outcome::default();
    restrictions(program, &mut out);
    let imports = program
        .items
        .iter()
        .any(|i| matches!(&i.kind,ItemKind::Import(d) if d.source=="foreign"));
    let imports = if imports { exports } else { &[] };
    if !backed {
        let mut resolved = imports.to_vec();
        if !resolved.is_empty() {
            contextualize(client, root, source, program, &mut resolved, &mut out)?;
        }
        native(program, &resolved, &mut out, false)?;
        return Ok(out);
    }
    let mut tree = program.clone();
    let mut policy = tree.items.iter().any(|i| {
        matches!(
            i.kind,
            ItemKind::TypeDecl(_)
                | ItemKind::TraitDecl(_)
                | ItemKind::ForBlock(_)
                | ItemKind::Import(_)
        )
    });
    walk_program_mut(&mut tree, &mut |e| {
        policy |= matches!(
            e.kind,
            ExprKind::Unwrap(_)
                | ExprKind::Match { .. }
                | ExprKind::Pipe { .. }
                | ExprKind::Construct { .. }
        )
    });
    let code = lower(tree, &mut out)?;
    ensure!(!code.contains("@ts-nocheck"), "unchecked lowering");
    with_probe(client, root, &code, &mut out, |p, out| {
        for method in ["getSyntacticDiagnostics", "getSemanticDiagnostics"] {
            let ds = p.ask(method, json!({}))?;
            if ds.is_null() {
                continue;
            }
            for d in ds.as_array().context("bad diagnostic array")? {
                ensure!(d["fileName"] == json!(p.file), "dependency failure: {d}");
                let (start, end) =
                    origin(source, program, &code, d).with_context(|| format!("{code}: {d}"))?;
                out.errors.push((format!("TS{}", d["code"]), start, end));
            }
        }
        Ok(())
    })?;
    // Keep annotations for assignability checks above. Ask separately for
    // inferred results; querying the annotated signature would echo the input.
    let mut inference = program.clone();
    for item in &mut inference.items {
        if let ItemKind::Function(f) = &mut item.kind
            && f.name == "probe"
        {
            f.return_type = None;
        }
    }
    let code = lower(inference, &mut out)?;
    with_probe(client, root, &code, &mut out, |p, out| {
        let ty = p.return_type(&code)?;
        let flags = ty["flags"].as_u64().context("missing result flags")?;
        out.result = format!("flags:{flags}");
        if flags & 3 != 0 && out.errors.is_empty() {
            let f = program
                .items
                .iter()
                .find_map(|i| match &i.kind {
                    ItemKind::Function(f) if f.name == "probe" => Some(f),
                    _ => None,
                })
                .context("probe")?;
            out.errors.push((
                "unchecked-result".into(),
                f.body.span.start,
                f.body.span.end,
            ));
        }
        Ok(())
    })?;
    if policy {
        out.policy_pass = true;
        native(program, imports, &mut out, true)?;
    }
    Ok(out)
}

pub fn run(root: &Path) -> Result<Value> {
    let exports = parse_dts_exports(&root.join("foreign.d.ts")).map_err(anyhow::Error::msg)?;
    let mut report = json!({});
    for (label, backed) in [("hybrid", false), ("ts_backed", true)] {
        let mut client = Client::new(Mode::Native, root)?;
        let mut rows = Vec::new();
        let mut times = Vec::new();
        for case in CASES {
            let mut control_passed = false;
            for (valid, src) in [(true, case.valid), (false, case.invalid)] {
                let program = Parser::parse(src)
                    .map_err(|e| anyhow::anyhow!("{}: {src} {e:?}", case.name))?;
                let start = Instant::now();
                let out = candidate(&mut client, root, src, &program, &exports, backed)
                    .with_context(|| format!("{label}: {} {src}", case.name))?;
                times.push(start.elapsed().as_micros());
                for (_, a, b) in &out.errors {
                    ensure!(
                        a < b && src.get(*a..*b).is_some(),
                        "invalid source span {}: {:?}",
                        case.name,
                        out.errors
                    );
                }
                let correct = if valid {
                    control_passed = out.errors.is_empty();
                    control_passed
                } else {
                    let pos = src.find(case.anchor).context("missing invalid anchor")?;
                    control_passed
                        && out
                            .errors
                            .iter()
                            .any(|(_, a, b)| *a < pos + case.anchor.len() && *b > pos)
                };
                rows.push(json!({"case":case.name,"valid":valid,"matched":correct,"errors":out.errors,"result":out.result,"requests":out.queries,"native_policy_pass":out.policy_pass}));
            }
        }
        client.close()?;
        times.sort_unstable();
        report[label] = json!({"cases":rows,"p50_us":times[(times.len()-1)/2],"p95_us":times[(times.len()*95).div_ceil(100)-1]});
    }
    Ok(report)
}
