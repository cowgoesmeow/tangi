//! Registry-derived inventory. References are not confused with branch coverage.
use std::collections::BTreeSet;
use std::fmt::Write;
use std::path::Path;
use tangi_core::checker::Type;
use tangi_core::stdlib::StdlibRegistry;

fn qualified_reference(source: &str, operation: &str) -> bool {
    source.match_indices(operation).any(|(start, _)| {
        let before = source[..start].chars().next_back();
        let after = source[start + operation.len()..].chars().next();
        !before.is_some_and(|c| c.is_alphanumeric() || c == '_')
            && !after.is_some_and(|c| c.is_alphanumeric() || c == '_')
    })
}

fn host_contract(module: &str) -> &'static str {
    match module {
        "Http" => {
            "fetch/Response; transport and body errors become Err(Error); HTTP status remains Ok(Response)"
        }
        "URL" => "host URL; invalid or unavailable constructor becomes Err(ParseError)",
        "URLSearchParams" => {
            "host URLSearchParams; native form encoding; unavailable constructor throws"
        }
        "Date" => "host Date/time zone; invalid Date retained; toIso can throw RangeError",
        "RegExp" => {
            "host RegExp; compile catches syntax errors; test/exec retain native lastIndex state"
        }
        "JSON" => {
            "host JSON; parse catches syntax errors, does not validate schema; stringify retains native throws/undefined"
        }
        "Promise" => {
            "host Promise and timers; rejection is not a typed domain error; allSettled normalizes reasons"
        }
        "Console" => "host console; effects and host errors retained",
        "Model" => {
            "deterministic finite transitions; throw on an invalid edge or invariant violation"
        }
        "Contract" => "always checked; false throws a labelled contract violation",
        "Property" => "deterministic bounded samples; reports a reduced failure, not a proof",
        "Number" | "Math" => {
            "native IEEE-754/Math; no finite-value guarantee; native RangeError retained"
        }
        "Array" => {
            "native arrays/iterators; groupBy requires Object.groupBy; sparse policy is operation-specific"
        }
        "Map" | "Set" => {
            "host Map/Set; insertion order and native key equality; structural collection equality is compiler-generated"
        }
        "Record" => {
            "native Object own-key operations; symbols/non-enumerable keys excluded from enumeration"
        }
        _ => {
            "inlined JavaScript; callback throws propagate; undefined alone represents Option absence"
        }
    }
}

fn owner(module: &str, name: &str) -> &'static str {
    match (module, name) {
        ("RegExp", "exec") => "regex capture contract (task 50)",
        ("JSON", "stringify") => "JSON output contract (task 51)",
        ("Result", "all" | "any" | "values" | "partition") => "sparse Result traversal (task 52)",
        ("Option", _) => "representable absence and Option contracts (tasks 11/54)",
        ("Array", _) => "call forms and sparse array contracts (tasks 7/8/49)",
        ("Map" | "Set", _) => "collection contracts (task 9)",
        ("Record", _) => "own-record contracts (task 10)",
        ("Result", _) => "Result recovery/accumulation contracts (task 12)",
        ("Promise", _) => "async sequencing/rejection contracts (task 13)",
        ("String" | "RegExp", _) => "Unicode and regex contracts (task 14)",
        ("Number" | "Math", _) => "numeric contracts (task 15)",
        ("JSON", _) => "parse versus validation boundary (task 16)",
        ("URL" | "URLSearchParams" | "Date" | "Http", _) => "host adapter contracts (task 17)",
        _ => "registry audit exclusions (tasks 3/6)",
    }
}

#[test]
fn registry_contract_inventory() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let tests = root.join("crates/tangi-core/tests");
    let fixtures = tests.join("fixtures/stdlib_contracts");
    let mut evidence = Vec::new();
    let mut add_cases = |path: std::path::PathBuf| {
        let source = std::fs::read_to_string(&path).unwrap();
        for case in source.split("#[test]").skip(1) {
            if let Some(name) = case.lines().find_map(|line| {
                line.trim()
                    .strip_prefix("fn ")
                    .and_then(|line| line.split_once('(').map(|(name, _)| name.to_string()))
            }) {
                evidence.push((path.clone(), case.to_string(), false, name));
            }
        }
    };
    for entry in std::fs::read_dir(&tests).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|ext| ext == "rs")
            && path.file_name().unwrap() != "stdlib_registry_report.rs"
        {
            add_cases(path);
        }
    }
    for relative in [
        "crates/tangi-core/src/checker/tests.rs",
        "crates/tangi-core/src/codegen/tests.rs",
        "crates/tangi-core/src/stdlib/mod.rs",
    ] {
        add_cases(root.join(relative));
    }
    for entry in std::fs::read_dir(fixtures).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|ext| ext == "tangi") {
            assert!(
                path.with_extension("ts").is_file(),
                "missing driver: {}",
                path.display()
            );
            evidence.push((
                path.clone(),
                std::fs::read_to_string(path).unwrap(),
                true,
                "roadmap_registry_contract_fixtures".to_string(),
            ));
        }
    }
    evidence.sort_by(|a, b| a.0.cmp(&b.0));
    let llms = std::fs::read_to_string(root.join("docs/llms.txt")).unwrap();
    let registry = StdlibRegistry::new();
    let mut seen = BTreeSet::new();
    let mut report = String::from("# Registry contract inventory\n\n");
    report.push_str("Generated from StdlibRegistry, not a copied operation list. Signatures are the same public types queried by the checker/editor; templates are the registered emitter contracts. Generic IDs (?Tn) are registry variables, not independent generics at each occurrence.\n\n");
    report.push_str("Evidence labels: fixture references identify a runnable Tangi+strict-TS+Node case; Rust references can include negative diagnostics and are NOT counted as runtime coverage. A passed fixture proves its assertions, not every branch of every mentioned operation. Missing references are explicit exclusions, never inferred passes. Native receiver methods are distinct JS APIs; only direct and qualified pipe forms are registry-wide contracts.\n\n");
    let verified = std::env::var("TANGI_STDLIB_FIXTURES_VERIFIED").as_deref() == Ok("1");
    writeln!(
        report,
        "Fixture run: {}\n",
        if verified {
            "passed by verify-stdlib-contracts.sh (raw log retained beside this report)"
        } else {
            "not executed by this inventory; run scripts/verify-stdlib-contracts.sh"
        }
    )
    .unwrap();
    let mut fixture_operations = 0;
    for function in registry.all_functions() {
        let operation = format!("{}.{}", function.module, function.name);
        assert!(
            seen.insert(operation.clone()),
            "duplicate registry entry {operation}"
        );
        let params: Vec<_> = function.params.iter().map(ToString::to_string).collect();
        let signature = format!("({}) -> {}", params.join(", "), function.return_type);
        let generics: BTreeSet<_> = signature
            .split(|c: char| !c.is_alphanumeric() && c != '?')
            .filter(|token| token.starts_with("?T"))
            .collect();
        let callbacks: Vec<_> = function
            .params
            .iter()
            .enumerate()
            .filter(|(_, ty)| matches!(ty, Type::Function { .. }))
            .map(|(index, ty)| format!("arg{index}: {ty}"))
            .collect();
        let references: Vec<_> = evidence
            .iter()
            .filter(|(_, source, _, _)| qualified_reference(source, &operation))
            .collect();
        let runnable: Vec<_> = references.iter().filter(|entry| entry.2).collect();
        if !runnable.is_empty() {
            fixture_operations += 1;
        }
        writeln!(report, "## {operation}\n\n- Signature: `{signature}`\n- Generic variables: `{generics:?}`\n- Callbacks: `{}`\n- Forms: {}\n- Host/failure contract: {}\n- Exact emitted template: `{}`\n- LLM help qualified reference: {} (text presence only, not semantic parity)\n- Audit owner: {}", callbacks.join("; "), if function.is_variadic() { "variadic direct; pipe inference is not asserted by this inventory" } else if function.params.is_empty() { "zero-argument direct; no receiver" } else if operation == "Promise.await" { "async-context await/qualified pipe; no ordinary synchronous call" } else { "direct (receiver first); qualified pipe (receiver supplied by pipe); native receiver semantics only where explicitly tested" }, host_contract(function.module), function.codegen.replace('\n', " "), qualified_reference(&llms, &operation), owner(function.module, function.name)).unwrap();
        if runnable.is_empty() {
            report.push_str("- Fixture coverage exclusion: no dedicated roadmap fixture; existing Rust references below are candidate evidence only. No runtime coverage claimed.\n");
        } else {
            for (path, _, _, case) in runnable {
                writeln!(report, "- Runnable fixture: `{}` + `.ts` driver; `cargo test --locked --profile ci -p tangi-core --test stdlib_audit_runtime {case} -- --exact --nocapture` ({})", path.strip_prefix(&root).unwrap().display(), if verified { "fixture batch passed" } else { "not run" }).unwrap();
            }
        }
        for (path, _, is_fixture, case) in references {
            if !is_fixture {
                writeln!(report, "- Existing regression reference: `{}::{case}` (positive/negative source reference; not counted)", path.strip_prefix(&root).unwrap().display()).unwrap();
            }
        }
        report.push('\n');
    }
    writeln!(report, "## Totals\n\n{} registered operations; {fixture_operations} have dedicated runnable fixture references; {} explicit fixture exclusions. These are operation-reference counts, not execution/branch coverage percentages.", seen.len(), seen.len() - fixture_operations).unwrap();
    if let Some(path) = std::env::var_os("TANGI_STDLIB_REPORT") {
        std::fs::write(path, report).unwrap();
    } else {
        print!("{report}");
    }
}
