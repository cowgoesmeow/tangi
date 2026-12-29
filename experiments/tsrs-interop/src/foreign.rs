use std::path::Path;

use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

use crate::session::Client;

fn number(value: &Value, key: &str) -> Result<u64> {
    value[key]
        .as_u64()
        .with_context(|| format!("missing {key}: {value}"))
}

struct Probe<'a> {
    client: &'a mut Client,
    snapshot: u64,
    project: u64,
}

impl Probe<'_> {
    fn query(&mut self, method: &str, mut params: Value) -> Result<Value> {
        params["snapshot"] = json!(self.snapshot);
        params["project"] = json!(self.project);
        self.client.call(method, params)
    }

    fn symbol_type(&mut self, symbol: &Value) -> Result<Value> {
        self.query("getTypeOfSymbol", json!({"symbol":symbol["reference"]}))
    }

    fn property(&mut self, ty: &Value, name: &str) -> Result<Value> {
        let symbol = self.query("getPropertyOfType", json!({"type":ty["id"],"name":name}))?;
        ensure!(!symbol.is_null(), "missing property {name}: {ty}");
        self.symbol_type(&symbol)
    }

    fn diagnostics(&mut self) -> Result<Vec<Value>> {
        let value = self.query("getSemanticDiagnostics", json!({}))?;
        if value.is_null() {
            return Ok(Vec::new());
        }
        Ok(value.as_array().context("diagnostics not array")?.clone())
    }
}

/// E3: identical protocol requests and assertions for the native and official engines.
/// Package code is queried, never executed (in particular no AI/network calls occur).
pub fn run(client: &mut Client, root: &Path) -> Result<Value> {
    ensure!(root.is_absolute(), "foreign fixture root must be absolute");
    let config = root.join("tsconfig.json");
    let file = root.join("probe.ts");
    let source = std::fs::read_to_string(&file)?;
    let opened = client.call("createSnapshot", json!({"openProjects":[config]}))?;
    let snapshot = number(&opened, "snapshot")?;
    let result = (|| -> Result<Value> {
        let project = opened["projects"]
            .as_array()
            .context("missing projects")?
            .iter()
            .find(|p| p["configFileName"] == json!(config))
            .context("foreign configured project missing")?;
        let mut probe = Probe {
            client,
            snapshot,
            project: number(project, "handle")?,
        };
        let diagnostics = probe.diagnostics()?;
        ensure!(
            diagnostics.is_empty(),
            "positive foreign corpus has diagnostics: {diagnostics:?}"
        );
        let module = probe.query("getSymbolOfSourceFile", json!({"file":file}))?;
        let exports = probe.query("getExportsOfModule", json!({"symbol":module["reference"]}))?;
        let exports = exports.as_array().context("exports not array")?;
        let mut evidence = serde_json::Map::new();
        // Flags are protocol TypeFlags, not compiler object identities. Inspect the
        // selected leaf only: recursively expanding Kysely/Effect types is unnecessary.
        for (path, expected) in [
            ("generic.name", 32),
            ("generic.count", 64),
            ("stringCall", 32),
            ("numberCall", 64),
            ("user.name", 32),
            ("user.age", 64),
            ("stateCount", 64),
            ("formatted", 32),
            ("workspace.name", 32),
            ("workspace.count", 64),
            ("row.id", 64),
            ("row.name", 32),
            ("drizzleRow.name", 32),
            ("effectValue", 32),
            ("anyEscape", 64),
            ("assertionEscape", 64),
            ("aliasEscape", 64),
            ("varianceEscape", 32),
            ("optionalEscape", 32),
        ] {
            let mut parts = path.split('.');
            let name = parts.next().context("empty assertion path")?;
            let symbol = exports
                .iter()
                .find(|s| s["name"] == name)
                .with_context(|| format!("missing export {name}"))?;
            let mut ty = probe.symbol_type(symbol)?;
            for property in parts {
                ty = probe.property(&ty, property)?;
            }
            ensure!(
                number(&ty, "flags")? & expected != 0,
                "{path}: expected flags {expected}, got {ty}"
            );
            evidence.insert(path.into(), json!({"flags":ty["flags"]}));
        }
        for name in ["nested", "drizzleRow"] {
            let symbol = exports
                .iter()
                .find(|s| s["name"] == name)
                .context("union export missing")?;
            let mut ty = probe.symbol_type(symbol)?;
            if name == "drizzleRow" {
                ty = probe.property(&ty, "age")?;
            }
            ensure!(
                number(&ty, "flags")? == 1 << 27,
                "optional/nullable type lost: {name}: {ty}"
            );
            let members = probe.query("getTypesOfType", json!({"objectId":ty["id"]}))?;
            let mut member_flags = members
                .as_array()
                .context("union members missing")?
                .iter()
                .map(|member| number(member, "flags"))
                .collect::<Result<Vec<_>>>()?;
            member_flags.sort_unstable();
            let expected = if name == "nested" {
                vec![4, 32]
            } else {
                vec![8, 64]
            };
            ensure!(
                member_flags == expected,
                "{name}: incorrect union members {member_flags:?}"
            );
            evidence.insert(
                format!("{name}.union"),
                json!({"flags":ty["flags"],"memberFlags":member_flags}),
            );
        }
        let mut signature_evidence = serde_json::Map::new();
        for (name, count) in [("identity", 1), ("overloaded", 2)] {
            let symbol = exports
                .iter()
                .find(|s| s["name"] == name)
                .context("function export missing")?;
            let ty = probe.symbol_type(symbol)?;
            let signatures =
                probe.query("getSignaturesOfType", json!({"type":ty["id"],"kind":0}))?;
            let signatures = signatures.as_array().context("signatures not array")?;
            ensure!(signatures.len() == count, "{name}: wrong overload count");
            let mut returns = Vec::new();
            for signature in signatures {
                ensure!(
                    signature["parameters"]
                        .as_array()
                        .context("parameters missing")?
                        .len()
                        == 1,
                    "{name}: wrong arity"
                );
                let returned = probe.query(
                    "getReturnTypeOfSignature",
                    json!({"objectId":signature["id"]}),
                )?;
                returns.push(returned["flags"].clone());
                if name == "identity" {
                    let parameters = probe.query(
                        "getTypeParametersOfSignature",
                        json!({"objectId":signature["id"]}),
                    )?;
                    ensure!(
                        parameters
                            .as_array()
                            .context("type parameters missing")?
                            .len()
                            == 1
                            && parameters[0]["id"] == returned["id"],
                        "generic identity signature lost T"
                    );
                }
            }
            if name == "overloaded" {
                ensure!(
                    returns == vec![json!(32), json!(64)],
                    "overload return types changed: {returns:?}"
                );
            }
            signature_evidence.insert(name.into(), json!({"count":count,"returnFlags":returns}));
        }
        // Assert promise/stream structure without serializing compiler-specific names.
        for (name, member) in [
            ("selected", "then"),
            ("aiResult", "then"),
            ("aiText", "then"),
            ("aiStream", "getReader"),
            ("date", "getTime"),
        ] {
            let symbol = exports
                .iter()
                .find(|s| s["name"] == name)
                .context("structural export missing")?;
            let ty = probe.symbol_type(symbol)?;
            let member_ty = probe.property(&ty, member)?;
            let signatures = probe.query(
                "getSignaturesOfType",
                json!({"type":member_ty["id"],"kind":0}),
            )?;
            ensure!(
                !signatures
                    .as_array()
                    .context("member signatures missing")?
                    .is_empty(),
                "{name}.{member} is not callable"
            );
            evidence.insert(format!("{name}.{member}"), json!({"callable":true}));
        }
        // Each invalid expression lives only in a virtual snapshot, preserving all
        // contextual imports and callback context of the positive project.
        let mut negatives = serde_json::Map::new();
        for (name, expression, code) in [
            ("overload", "overloaded(true);", 2769),
            ("zod", "const invalid: number = user.name;", 2322),
            (
                "hono",
                "app.get('/bad', c => { const invalid: number = c.env.TOKEN; return c.text(String(invalid)); });",
                2322,
            ),
            (
                "react",
                "state[1](previous => ({ count: previous.count.toUpperCase() }));",
                2339,
            ),
            ("date", "addDays(new Date(), 'tomorrow');", 2345),
            (
                "workspace",
                "const invalid: boolean = workspace.count;",
                2322,
            ),
            ("kysely", "db.selectFrom('person').select('missing');", 2769),
            ("drizzle", "const invalid: number = drizzleRow.name;", 2322),
            ("effect", "const invalid: number = effectValue;", 2322),
            (
                "ai",
                "aiResult.then(result => { const invalid: number = result.text; });",
                2322,
            ),
        ] {
            let virtual_source = format!("{source}\n{expression}\n");
            let next = probe.client.call("updateSnapshot",json!({"snapshot":snapshot,"changes":{"fileSystem":{"kind":"layer","files":{file.to_string_lossy().as_ref():virtual_source}},"ensurePrograms":true}}))?;
            let next_id = number(&next, "snapshot")?;
            let tested = (|| -> Result<Value> {
                let mut virtual_probe = Probe {
                    client: probe.client,
                    snapshot: next_id,
                    project: probe.project,
                };
                let diagnostics = virtual_probe.diagnostics()?;
                ensure!(
                    diagnostics.len() == 1,
                    "{name}: expected one diagnostic, got {diagnostics:?}"
                );
                let diagnostic = &diagnostics[0];
                ensure!(
                    diagnostic["code"] == code,
                    "{name}: wrong diagnostic {diagnostic}"
                );
                ensure!(
                    diagnostic["fileName"] == json!(file),
                    "{name}: wrong diagnostic file"
                );
                let start = number(diagnostic, "pos")? as usize;
                let end = number(diagnostic, "end")? as usize;
                ensure!(
                    start >= source.len() && end > start && end <= virtual_source.len(),
                    "{name}: diagnostic outside virtual expression"
                );
                let expected_token = match name {
                    "overload" => "true",
                    "react" => "toUpperCase",
                    "date" => "'tomorrow'",
                    "kysely" => "'missing'",
                    _ => "invalid",
                };
                ensure!(
                    &virtual_source[start..end] == expected_token,
                    "{name}: wrong diagnostic token"
                );
                Ok(json!({"code":code,"expressionSpan":[start-source.len()-1,end-source.len()-1]}))
            })();
            probe.client.release(next_id)?;
            negatives.insert(name.into(), tested?);
        }
        Ok(
            json!({"types":evidence,"signatures":signature_evidence,"negativeVirtualExpressions":negatives,"positiveDiagnostics":0,"escapeHatches":{"any":"accepted","assertion":"accepted","mutableAlias":"accepted","arrayVariance":"accepted","optionalNonNullAssertion":"accepted"},"limitations":["TypeScript accepts escape hatches; Tangi must reject or explicitly fence them", "AI SDK types only; no provider requests", "No eager expansion of recursive package types"]}),
        )
    })();
    client.release(snapshot)?;
    result
}
