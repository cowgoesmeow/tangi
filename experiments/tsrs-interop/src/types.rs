use std::path::Path;

use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

use crate::session::Client;

fn number(value: &Value, key: &str) -> Result<u64> {
    value[key]
        .as_u64()
        .with_context(|| format!("missing numeric {key}: {value}"))
}

fn array(value: &Value) -> Result<&Vec<Value>> {
    value
        .as_array()
        .with_context(|| format!("expected array: {value}"))
}

fn query(
    client: &mut Client,
    snapshot: u64,
    project: u64,
    method: &str,
    mut params: Value,
) -> Result<Value> {
    params["snapshot"] = json!(snapshot);
    params["project"] = json!(project);
    client.call(method, params)
}

fn flags(value: &Value, expected: u64) -> Result<()> {
    ensure!(
        number(value, "flags")? & expected != 0,
        "unexpected structured type: {value}"
    );
    Ok(())
}

fn failure(result: Result<Value>) -> Result<String> {
    match result {
        Ok(value) => anyhow::bail!("expected controlled failure, received {value}"),
        Err(error) => Ok(error.to_string()),
    }
}

fn project(snapshot: &Value, config: &str) -> Result<u64> {
    let item = array(&snapshot["projects"])?
        .iter()
        .find(|p| p["configFileName"] == config)
        .context("configured project missing")?;
    number(item, "handle")
}

pub fn run(client: &mut Client, root: &Path) -> Result<Value> {
    let config = root.join("tsconfig.json").to_string_lossy().into_owned();
    let file = root.join("index.ts").to_string_lossy().into_owned();
    let invalid = root.join("invalid.ts").to_string_lossy().into_owned();
    let source = std::fs::read_to_string(&file)?;
    let opened = client.call("createSnapshot", json!({"openProjects": [&config]}))?;
    let snapshot = number(&opened, "snapshot")?;
    let project = project(&opened, &config)?;
    let module = query(
        client,
        snapshot,
        project,
        "getSymbolOfSourceFile",
        json!({"file": file}),
    )?;
    let exports = query(
        client,
        snapshot,
        project,
        "getExportsOfModule",
        json!({"symbol": module["reference"]}),
    )?;
    let export = |name: &str| -> Result<Value> {
        array(&exports)?
            .iter()
            .find(|s| s["name"] == name)
            .cloned()
            .with_context(|| format!("missing export {name}"))
    };
    let identity = export("identity")?;
    ensure!(
        identity["reference"]["file"]["fileName"] == file,
        "wrong source location: {identity}"
    );
    ensure!(
        !array(&identity["declarations"])?.is_empty(),
        "missing declaration locations"
    );
    let position = source
        .find("identity<T>")
        .context("identity fixture missing")?;
    let located = query(
        client,
        snapshot,
        project,
        "getSymbolAtPosition",
        json!({"file":file,"position":position}),
    )?;
    ensure!(
        located["reference"] == identity["reference"],
        "source position resolves to another symbol"
    );
    let identity_type = query(
        client,
        snapshot,
        project,
        "getTypeOfSymbol",
        json!({"symbol":identity["reference"]}),
    )?;
    flags(&identity_type, 1 << 20)?;
    let signatures = query(
        client,
        snapshot,
        project,
        "getSignaturesOfType",
        json!({"type":identity_type["id"],"kind":0}),
    )?;
    ensure!(
        array(&signatures)?.len() == 1,
        "identity signature count: {signatures}"
    );
    let signature = &signatures[0];
    ensure!(
        array(&signature["parameters"])?.len() == 1,
        "identity parameter count: {signature}"
    );
    let parameters = query(
        client,
        snapshot,
        project,
        "getTypeParametersOfSignature",
        json!({"objectId":signature["id"]}),
    )?;
    ensure!(
        array(&parameters)?.len() == 1,
        "generic parameter count: {parameters}"
    );
    flags(&parameters[0], 1 << 19)?;
    let returned = query(
        client,
        snapshot,
        project,
        "getReturnTypeOfSignature",
        json!({"objectId":signature["id"]}),
    )?;
    ensure!(
        returned["id"] == parameters[0]["id"],
        "identity does not return T"
    );
    let a = export("a")?;
    let record = query(
        client,
        snapshot,
        project,
        "getTypeOfSymbol",
        json!({"symbol":a["reference"]}),
    )?;
    flags(&record, 1 << 20)?;
    let properties = query(
        client,
        snapshot,
        project,
        "getPropertiesOfType",
        json!({"type":record["id"]}),
    )?;
    ensure!(
        array(&properties)?.len() == 2,
        "record properties: {properties}"
    );
    let mut property_evidence = serde_json::Map::new();
    for (name, expected) in [("id", 64), ("name", 32)] {
        let property = array(&properties)?
            .iter()
            .find(|p| p["name"] == name)
            .context("record property missing")?;
        let ty = query(
            client,
            snapshot,
            project,
            "getTypeOfSymbol",
            json!({"symbol":property["reference"]}),
        )?;
        flags(&ty, expected)?;
        property_evidence.insert(name.into(), json!({"flags":ty["flags"]}));
    }
    let mut inferred = serde_json::Map::new();
    for (name, expected) in [("b", 64), ("c", 32)] {
        let symbol = export(name)?;
        let ty = query(
            client,
            snapshot,
            project,
            "getTypeOfSymbol",
            json!({"symbol":symbol["reference"]}),
        )?;
        flags(&ty, expected)?;
        inferred.insert(name.into(), json!({"flags":ty["flags"]}));
    }
    let select = export("select")?;
    let select_type = query(
        client,
        snapshot,
        project,
        "getTypeOfSymbol",
        json!({"symbol":select["reference"]}),
    )?;
    let overloads = query(
        client,
        snapshot,
        project,
        "getSignaturesOfType",
        json!({"type":select_type["id"],"kind":0}),
    )?;
    ensure!(
        array(&overloads)?.len() == 2,
        "expected two public overloads: {overloads}"
    );
    for (signature, expected) in array(&overloads)?.iter().zip([64, 32]) {
        let ty = query(
            client,
            snapshot,
            project,
            "getReturnTypeOfSignature",
            json!({"objectId":signature["id"]}),
        )?;
        flags(&ty, expected)?;
    }
    let module_type = query(
        client,
        snapshot,
        project,
        "getTypeOfSymbol",
        json!({"symbol":module["reference"]}),
    )?;
    let unknown = query(
        client,
        snapshot,
        project,
        "getPropertyOfType",
        json!({"type":module_type["id"],"name":"__missing_export__"}),
    )?;
    ensure!(
        unknown.is_null(),
        "unknown export unexpectedly exists: {unknown}"
    );
    let malformed = failure(query(
        client,
        snapshot,
        project,
        "getTypeAtPosition",
        json!({"file":file,"position":"not a position"}),
    ))?;
    ensure!(
        malformed.contains("invalid request") && malformed.contains("position"),
        "{malformed}"
    );
    let diagnostics = query(
        client,
        snapshot,
        project,
        "getSemanticDiagnostics",
        json!({}),
    )?;
    ensure!(
        array(&diagnostics)?.len() == 1,
        "expected exactly one invalid-call diagnostic: {diagnostics}"
    );
    let diagnostic = &diagnostics[0];
    let invalid_source = std::fs::read_to_string(&invalid)?;
    let start = invalid_source
        .find("true")
        .context("invalid fixture missing true")?;
    ensure!(
        diagnostic["code"] == 2769,
        "wrong diagnostic code: {diagnostic}"
    );
    ensure!(
        diagnostic["fileName"] == invalid,
        "wrong diagnostic file: {diagnostic}"
    );
    ensure!(
        diagnostic["pos"] == start && diagnostic["end"] == start + 4,
        "wrong diagnostic span: {diagnostic}"
    );
    ensure!(
        diagnostic["startPosition"] == json!({"line":1,"character":7}),
        "wrong diagnostic position: {diagnostic}"
    );

    // Replace the source only in the new snapshot; the original stays live.
    let changed = source.replace("id: 1", "id: 'updated'");
    ensure!(changed != source, "update fixture did not change");
    let update = client.call(
        "updateSnapshot",
        json!({"snapshot":snapshot,"changes":{
            "fileSystem":{"kind":"layer","files":{(file.as_str()):changed}},"ensurePrograms":true
        }}),
    )?;
    let next = number(&update, "snapshot")?;
    let next_project = array(&update["projects"])?
        .iter()
        .find(|p| p["configFileName"] == config)
        .map(|p| number(p, "handle"))
        .transpose()?
        .unwrap_or(project);
    let stale_update = failure(query(
        client,
        next,
        next_project,
        "getTypeOfSymbol",
        json!({"symbol":a["reference"]}),
    ))?;
    ensure!(
        stale_update.contains("source file is not part of the requested program"),
        "{stale_update}"
    );
    let old_record = query(
        client,
        snapshot,
        project,
        "getPropertiesOfType",
        json!({"type":record["id"]}),
    )?;
    ensure!(
        array(&old_record)?.len() == 2,
        "retained snapshot was invalidated by update"
    );
    let next_a = query(
        client,
        next,
        next_project,
        "getSymbolAtPosition",
        json!({"file":file,"position":source.find("a =").context("a fixture missing")?}),
    )?;
    let next_type = query(
        client,
        next,
        next_project,
        "getTypeOfSymbol",
        json!({"symbol":next_a["reference"]}),
    )?;
    let next_id = query(
        client,
        next,
        next_project,
        "getPropertyOfType",
        json!({"type":next_type["id"],"name":"id"}),
    )?;
    let next_id_type = query(
        client,
        next,
        next_project,
        "getTypeOfSymbol",
        json!({"symbol":next_id["reference"]}),
    )?;
    flags(&next_id_type, 32)?;
    client.release(snapshot)?;
    let stale_release = failure(query(
        client,
        snapshot,
        project,
        "getPropertiesOfType",
        json!({"type":record["id"]}),
    ))?;
    ensure!(
        stale_release.contains(&format!("snapshot {snapshot} not found")),
        "{stale_release}"
    );
    // Failure must not poison the live snapshot.
    let recovered = query(
        client,
        next,
        next_project,
        "getTypeOfSymbol",
        json!({"symbol":next_a["reference"]}),
    )?;
    ensure!(
        recovered["id"] == next_type["id"],
        "failed request poisoned live checker"
    );
    client.release(next)?;
    let reopened = client.call("createSnapshot", json!({"openProjects":[config]}))?;
    let fresh = number(&reopened, "snapshot")?;
    let fresh_project = self::project(&reopened, &config)?;
    let recovered = query(
        client,
        fresh,
        fresh_project,
        "getTypeAtPosition",
        json!({"file":file,"position":source.find("b =").context("b fixture missing")?}),
    )?;
    flags(&recovered, 64)?;
    client.release(fresh)?;
    Ok(json!({
        "exports":array(&exports)?.iter().map(|s| &s["name"]).collect::<Vec<_>>(),
        "identity":{"signatureCount":1,"genericParameterFlags":parameters[0]["flags"],"returnsTypeParameter":true,
            "file":"index.ts","position":position,"declarationCount":array(&identity["declarations"])?.len()},
        "properties":property_evidence,"inferred":inferred,"overloadCount":2,
        "unknownExport":unknown,"malformedRequest":"invalid position",
        "invalidCall":{"file":"invalid.ts","code":diagnostic["code"],"start":diagnostic["pos"],
            "length":4,"startPosition":diagnostic["startPosition"]},
        "lifecycle":{"staleChangedFileSymbol":"rejected","retainedOldSnapshot":true,
            "updatedIdFlags":next_id_type["flags"],"releasedTypeHandle":"rejected","recovery":true}
    }))
}
