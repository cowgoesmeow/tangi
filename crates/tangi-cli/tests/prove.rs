use std::process::Command;

use serde_json::Value;

const SOURCE: &str = r#"export fn charge(price: number, credit: number): number {
    if credit >= price { 0 } else { price - credit }
}

fn valid(price: number, credit: number): boolean {
    price >= 0 && credit >= 0
}

fn fair(price: number, credit: number, paid: number): boolean {
    paid >= 0 && paid <= price &&
        (paid == 0 || paid + credit == price) &&
        (paid != 0 || credit >= price)
}"#;

fn check(source: &str, solver: bool) -> Value {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("rules.tg"), source).unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_tangi"));
    if !solver {
        command.env("PATH", root.path());
    }
    let output = command
        .current_dir(root.path())
        .args([
            "prove",
            "rules.tg",
            "charge",
            "--requires",
            "valid",
            "--ensures",
            "fair",
            "--json",
        ])
        .output()
        .unwrap();
    let report: Value = serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&output.stderr)));
    let outcome = report["outcome"].clone();
    assert_eq!(
        output.status.success(),
        outcome["status"] == "proved",
        "{report}"
    );
    outcome
}

#[test]
fn no_proof_for_unsupported_or_unavailable_solver() {
    assert_eq!(check(SOURCE, false)["status"], "unknown");
    for (from, to) in [
        ("price - credit", "price * credit"),
        ("price - credit", "price / credit"),
        ("price - credit", "0.1"),
        ("price - credit", "charge(price, credit)"),
        ("paid: number", "paid: boolean"),
        ("fn charge", "async fn charge"),
        ("price - credit", "missing"),
    ] {
        assert_eq!(
            check(&SOURCE.replace(from, to), false)["status"],
            "unsupported",
            "{to}"
        );
    }
}

#[test]
#[ignore = "requires Z3 on PATH"]
fn solver_proves_and_refutes_the_same_rule_without_vacuity() {
    let success = check(SOURCE, true);
    assert_eq!(success["status"], "proved", "{success}");
    let failure = check(
        &SOURCE.replace(
            "credit >= price { 0 }",
            "credit >= price { price - credit }",
        ),
        true,
    );
    assert_eq!(failure["status"], "counterexample", "{failure}");
    let inputs = &failure["inputs"];
    let price = inputs["price"].as_i64().unwrap();
    let credit = inputs["credit"].as_i64().unwrap();
    assert!(credit > price && price >= 0);
    assert_eq!(failure["result"], price - credit);
    assert_eq!(
        check(&SOURCE.replace("credit >= 0", "price < 0"), true)["status"],
        "inconsistent"
    );
    let bools = "fn charge(x: boolean): boolean { !x } fn valid(x: boolean): boolean { x } fn fair(x: boolean, y: boolean): boolean { x == y }";
    let example = check(bools, true);
    assert_eq!(example["inputs"]["x"], true);
    assert_eq!(example["result"], false);
    let edge = "fn charge(x: number): number { x - 1 } fn valid(x: number): boolean { x < -2147483647 } fn fair(x: number, y: number): boolean { x < y }";
    assert_eq!(check(edge, true)["result"], -2147483649_i64);
}

#[test]
#[ignore = "requires Z3 and Bun on PATH"]
fn proof_of_double_negation_matches_emitted_typescript() {
    let source = "export fn charge(x: number): number { - -x } fn valid(x: number): boolean { true } fn fair(x: number, y: number): boolean { x == y }";
    assert_eq!(check(source, true)["status"], "proved");
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("rules.tg"), source).unwrap();
    assert!(
        Command::new(env!("CARGO_BIN_EXE_tangi"))
            .current_dir(root.path())
            .args(["build", "rules.tg"])
            .status()
            .unwrap()
            .success()
    );
    assert!(Command::new("bun").current_dir(root.path()).args(["-e", "import {charge} from './.tangi/rules.ts'; for (const x of [-2147483648, 0, 5, 2147483647]) if (charge(x) !== x) throw Error('decrement')"]).status().unwrap().success());
}

#[test]
fn baseline_must_not_alias_the_edited_file() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("rules.tg");
    std::fs::write(&file, SOURCE).unwrap();
    let mut aliases = vec![file.clone(), root.path().join("link.tg")];
    std::fs::hard_link(&file, &aliases[1]).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let link = root
            .path()
            .join(std::ffi::OsStr::from_bytes(b"nonutf-\xff.tg"));
        std::os::unix::fs::symlink(&file, &link).unwrap();
        aliases.push(link);
    }
    for alias in aliases.drain(..) {
        let output = Command::new(env!("CARGO_BIN_EXE_tangi"))
            .arg("prove")
            .arg(&file)
            .args([
                "charge",
                "--requires",
                "valid",
                "--ensures",
                "fair",
                "--json",
                "--against",
            ])
            .arg(alias)
            .output()
            .unwrap();
        let report: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert!(!output.status.success());
        assert_eq!(report["outcome"]["status"], "unsupported");
        assert_eq!(
            report["outcome"]["reason"],
            "baseline must be a separate file"
        );
    }
}

fn compare(baseline: &str, candidate: &str) -> Value {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("trusted.tg"), baseline).unwrap();
    std::fs::write(root.path().join("rules.tg"), candidate).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_tangi"))
        .current_dir(root.path())
        .args([
            "prove",
            "rules.tg",
            "charge",
            "--requires",
            "valid",
            "--ensures",
            "fair",
            "--against",
            "trusted.tg",
            "--json",
        ])
        .output()
        .unwrap();
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        output.status.success(),
        report["outcome"]["status"] == "proved",
        "{report}"
    );
    report
}

#[test]
fn refactors_cannot_change_assumptions_postconditions_or_named_inputs() {
    for (from, to) in [
        ("price >= 0", "price > 8"),
        ("paid >= 0", "true"),
        ("export fn", "fn"),
        ("price", "cost"),
    ] {
        let report = compare(SOURCE, &SOURCE.replace(from, to));
        assert_eq!(
            report["outcome"]["status"], "specification_changed",
            "{report}"
        );
    }
    assert_eq!(compare("", SOURCE)["outcome"]["status"], "unsupported");
}

#[test]
#[ignore = "requires Z3 on PATH"]
fn comparison_preserves_outputs_even_under_a_loose_specification() {
    let baseline = "export fn charge(x: number): number { x }\nfn valid(x: number): boolean { x >= 0 }\nfn fair(x: number, y: number): boolean { y >= 0 }\nfn unrelated(): number { 1 }";
    let same = compare(
        baseline,
        &baseline.replace("{ x }", "{ if x < 0 { 0 } else { x + 0 } }"),
    );
    assert_eq!(same["outcome"]["status"], "proved", "{same}");
    assert_eq!(same["context"][1]["line"], 2);
    assert_eq!(same["context"][1]["role"], "requires");
    assert!(
        same["context"][1]["source"]
            .as_str()
            .unwrap()
            .contains("x >= 0")
    );
    assert!(!same.to_string().contains("unrelated"));
    let changed = compare(baseline, &baseline.replace("{ x }", "{ 0 }"));
    let witness = &changed["outcome"];
    assert_eq!(witness["status"], "counterexample", "{changed}");
    assert_eq!(witness["result"], 0);
    assert!(witness["baselineResult"].as_i64().unwrap() > 0);
    assert_eq!(witness["inputs"]["x"], witness["baselineResult"]);
    let broken = baseline.replace("{ x }", "{ -1 }");
    assert_eq!(
        compare(&broken, &broken)["outcome"]["status"],
        "counterexample"
    );
}

fn native(source: &str, command: &str, name: Option<&str>) -> Value {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("native.tg");
    std::fs::write(&path, source).unwrap();
    let mut process = Command::new(env!("CARGO_BIN_EXE_tangi"));
    process.arg(command).arg(path);
    if let Some(name) = name {
        process.arg(name);
    }
    let output = process.arg("--json").output().unwrap();
    let report: Value = serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&output.stderr)));
    assert_eq!(
        output.status.success(),
        report["outcome"]["status"] == "proved",
        "{report}"
    );
    report
}

const NATIVE: &str = r#"
struct Visibility { showEmail: boolean, showPhone: boolean, showLocation: boolean }
type VisibilityPatch = { showEmail: Option<boolean>, showPhone: Option<boolean>, showLocation: Option<boolean> }
fn choose(current: boolean, patch: Option<boolean>): boolean {
    match patch { Some(value) -> value, None -> current }
}
fn updateVisibility(current: Visibility, patch: VisibilityPatch): Visibility
    ensures patch.showEmail == None implies result.showEmail == current.showEmail
    ensures patch.showPhone == None implies result.showPhone == current.showPhone
    ensures patch.showLocation == None implies result.showLocation == current.showLocation
{
    Visibility {
        showEmail: choose(current.showEmail, patch.showEmail),
        showPhone: choose(current.showPhone, patch.showPhone),
        showLocation: choose(current.showLocation, patch.showLocation),
    }
}
property "updating settings twice is idempotent" (current: Visibility, patch: VisibilityPatch,) {
    const once = updateVisibility(current, patch)
    const twice = updateVisibility(once, patch)
    assert once.showEmail == twice.showEmail
    assert once.showPhone == twice.showPhone
    assert once.showLocation == twice.showLocation
}
"#;

#[test]
#[ignore = "requires Z3 on PATH"]
fn native_records_options_and_typed_properties_are_proved() {
    let function = native(NATIVE, "prove", Some("updateVisibility"));
    assert_eq!(function["outcome"]["status"], "proved", "{function}");
    let property = native(
        NATIVE,
        "prove",
        Some("updating settings twice is idempotent"),
    );
    assert_eq!(property["outcome"]["status"], "proved", "{property}");
    let all = native(NATIVE, "verify", None);
    assert_eq!(all["outcome"]["status"], "proved", "{all}");
}

#[test]
#[ignore = "requires Z3 on PATH"]
fn native_record_counterexample_contains_typed_fields() {
    let broken = NATIVE.replace("None -> current", "None -> !current");
    let report = native(&broken, "prove", Some("updateVisibility"));
    assert_eq!(report["outcome"]["status"], "counterexample", "{report}");
    let inputs = &report["outcome"]["inputs"];
    let result = &report["outcome"]["result"];
    assert!(
        ["showEmail", "showPhone", "showLocation"]
            .iter()
            .any(|field| {
                inputs["patch"][field]["variant"] == "None"
                    && inputs["current"][field].as_bool().unwrap()
                        != result[field].as_bool().unwrap()
            }),
        "{report}"
    );
}

#[test]
#[ignore = "requires Z3 on PATH"]
fn caller_requires_are_path_sensitive_and_not_assumed() {
    let entry = native(
        "fn positive(x: number): number requires x > 0 { x }
fn caller(x: number): number requires positive(x) > 0 { x }
fn other(): boolean ensures result { true }",
        "verify",
        None,
    );
    assert_eq!(entry["outcome"]["status"], "unproved", "{entry}");
    let failed = &entry["outcome"]["results"][0]["outcome"];
    assert_eq!(failed["status"], "counterexample", "{entry}");
    assert!(failed["inputs"]["x"].as_i64().unwrap() <= 0);
    let source = r#"
fn positive(x: number): number requires x > 0 ensures result == x { x }
fn guarded(x: number): number ensures result >= 0 {
    if x > 0 { const value = positive(x)
        value } else { 0 }
}
fn bad(x: number): number ensures result == x { positive(x) }
"#;
    let safe = native(source, "prove", Some("guarded"));
    assert_eq!(safe["outcome"]["status"], "proved", "{safe}");
    let unsafe_call = native(source, "prove", Some("bad"));
    assert_eq!(
        unsafe_call["outcome"]["status"], "counterexample",
        "{unsafe_call}"
    );
    assert!(unsafe_call["outcome"]["inputs"]["x"].as_i64().unwrap() <= 0);
    let all = native(source, "verify", None);
    assert_eq!(all["outcome"]["status"], "unproved", "{all}");
}

#[test]
#[ignore = "requires Z3 on PATH"]
fn enum_payload_matches_and_grouped_declarations_are_native() {
    let source = r#"
enum Event { Empty, Changed { amount: number, enabled: boolean }, }
impl Event {
    fn amount(event: Event): number ensures result >= 0 {
        match event {
            Empty -> 0,
            Changed { amount, enabled } -> if enabled && amount > 0 { amount } else { 0 },
        }
    }
}
"#;
    let report = native(source, "prove", Some("Event.amount"));
    assert_eq!(report["outcome"]["status"], "proved", "{report}");
    let broken = source.replace("enabled && amount > 0", "enabled");
    let report = native(&broken, "prove", Some("Event.amount"));
    assert_eq!(report["outcome"]["status"], "counterexample", "{report}");
    assert_eq!(report["outcome"]["inputs"]["event"]["variant"], "Changed");
    assert!(
        report["outcome"]["inputs"]["event"]["fields"]["amount"]
            .as_i64()
            .unwrap()
            < 0
    );
}

#[test]
#[ignore = "requires Z3 on PATH"]
fn inconsistent_native_requires_never_prove_vacuously() {
    let source = "fn impossible(x: number): number requires x > 0 requires x < 0 ensures result == x invariant x != 0 { x }";
    let report = native(source, "prove", Some("impossible"));
    assert_eq!(report["outcome"]["status"], "inconsistent", "{report}");
    let all = native(
        "fn impossible(x: number): number requires x > 0 requires x < 0 { x }
fn other(): boolean ensures result { true }",
        "verify",
        None,
    );
    assert_eq!(
        all["outcome"]["results"][0]["outcome"]["status"], "inconsistent",
        "{all}"
    );
}

#[test]
fn shared_bindings_cannot_expand_symbolic_text_without_bound() {
    let mut source = String::from("fn expand(x0: number): number ensures result == 0 {\n");
    for i in 0..48 {
        source.push_str(&format!("const x{} = x{i} + x{i}\n", i + 1));
    }
    source.push_str("x48\n}");
    let report = native(&source, "prove", Some("expand"));
    assert_eq!(report["outcome"]["status"], "unsupported", "{report}");
    assert!(
        report["outcome"]["reason"]
            .as_str()
            .unwrap()
            .contains("symbolic text budget")
    );
}

#[test]
fn unsupported_native_effects_and_recursion_never_claim_proof() {
    for source in [
        "fn recursive(x: number): number ensures result == x { recursive(x) }",
        "fn fractional(x: number): number ensures result == x { x / 2 }",
    ] {
        let report = native(
            source,
            "prove",
            Some(if source.contains("recursive") {
                "recursive"
            } else {
                "fractional"
            }),
        );
        assert_eq!(report["outcome"]["status"], "unsupported", "{report}");
    }
}

fn native_against(baseline: &str, candidate: &str, name: &str) -> Value {
    let root = tempfile::tempdir().unwrap();
    let baseline_path = root.path().join("trusted.tg");
    let candidate_path = root.path().join("candidate.tg");
    std::fs::write(&baseline_path, baseline).unwrap();
    std::fs::write(&candidate_path, candidate).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_tangi"))
        .arg("prove")
        .arg(candidate_path)
        .arg(name)
        .arg("--against")
        .arg(baseline_path)
        .arg("--json")
        .output()
        .unwrap();
    let report: Value = serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&output.stderr)));
    assert_eq!(
        output.status.success(),
        report["outcome"]["status"] == "proved",
        "{report}"
    );
    report
}

#[test]
#[ignore = "requires Z3 on PATH"]
fn legacy_predicate_parameter_and_local_binding_renames_preserve_proofs() {
    let baseline = "fn charge(x: number): number { x }\nfn valid(input: number): boolean { const positive = input >= 0\npositive }\nfn fair(input: number, output: number): boolean { output >= input }";
    let candidate = baseline
        .replace("input", "argument")
        .replace("positive", "nonnegative");
    let report = compare(baseline, &candidate);
    assert_eq!(report["outcome"]["status"], "proved", "{report}");
}

#[test]
#[ignore = "requires Z3 on PATH"]
fn preconditions_cannot_discharge_their_own_caller_obligations() {
    let source = "fn positive(x: number): number requires x > 0 { x }\nfn circular(x: number): number requires positive(x) > 0 ensures result == x { x }";
    let report = native(source, "prove", Some("circular"));
    assert_eq!(report["outcome"]["status"], "counterexample", "{report}");
    assert!(report["outcome"]["inputs"]["x"].as_i64().unwrap() <= 0);
}

#[test]
#[ignore = "requires Z3 on PATH"]
fn native_instance_calls_preserve_caller_requirements() {
    let source = r#"
struct Counter { value: number }
impl Counter {
    fn checked(self): number requires self.value > 0 ensures result > 0 { self.value }
}
fn read(counter: Counter): number ensures result >= 0 {
    if counter.value > 0 { counter.checked() } else { 0 }
}
"#;
    let report = native(source, "prove", Some("read"));
    assert_eq!(report["outcome"]["status"], "proved", "{report}");
    let broken = source.replace(
        "counter.value > 0 { counter.checked()",
        "counter.value >= 0 { counter.checked()",
    );
    let report = native(&broken, "prove", Some("read"));
    assert_eq!(report["outcome"]["status"], "counterexample", "{report}");
    assert_eq!(report["outcome"]["inputs"]["counter"]["value"], 0);
}

#[test]
fn proofs_never_treat_equal_fields_as_reference_identity() {
    let report = native(
        "struct Row { flag: boolean }\nfn copy(row: Row): Row ensures result == row { Row { flag: row.flag } }",
        "prove",
        Some("copy"),
    );
    assert_eq!(report["outcome"]["status"], "unsupported", "{report}");
}

#[test]
fn native_baselines_preserve_clauses_helpers_and_nested_shapes() {
    let direct = "fn rule(x: number): boolean { x >= 0 }\nfn charge(x: number): number ensures rule(result) { if x >= 0 { x } else { 0 } }";
    let changed = native_against(direct, &direct.replace("x >= 0 }", "true }"), "charge");
    assert_eq!(
        changed["outcome"]["status"], "specification_changed",
        "{changed}"
    );
    let record = "struct Inner { flag: boolean }\nstruct Outer { inner: Inner }\nfn charge(value: Outer): Outer ensures result.inner.flag == value.inner.flag { value }";
    let changed = native_against(
        record,
        &record.replace("flag: boolean", "flag: number"),
        "charge",
    );
    assert_eq!(
        changed["outcome"]["status"], "specification_changed",
        "{changed}"
    );
    let property = "struct Inner { flag: boolean }\nproperty \"identity\" (value: Inner) { assert value.flag == value.flag }";
    let changed = native_against(
        property,
        &property.replace("flag: boolean", "flag: number"),
        "identity",
    );
    assert_eq!(
        changed["outcome"]["status"], "specification_changed",
        "{changed}"
    );
    let method = "struct State { flag: boolean }\nimpl State { fn valid(self): boolean { self.flag } }\nfn charge(value: State): State ensures result.valid() { value }";
    let changed = native_against(
        method,
        &method.replace("{ self.flag }", "{ true }"),
        "charge",
    );
    assert_eq!(
        changed["outcome"]["status"], "specification_changed",
        "{changed}"
    );
}

#[test]
fn ordinary_tests_and_ambiguous_names_are_not_property_proofs() {
    let ordinary = native(
        "test \"ordinary\" { assert true }",
        "prove",
        Some("ordinary"),
    );
    assert_eq!(ordinary["outcome"]["status"], "unsupported", "{ordinary}");
    let ambiguous = native(
        "fn duplicate(x: boolean): boolean ensures result == x { x }\nproperty \"duplicate\" (x: boolean) { assert x == x }",
        "prove",
        Some("duplicate"),
    );
    assert_eq!(ambiguous["outcome"]["status"], "unsupported", "{ambiguous}");
}

#[test]
#[ignore = "requires Z3 on PATH"]
fn option_false_witness_is_distinct_from_absence() {
    let source = "struct Patch { value: Option<boolean> }\nfn absent(patch: Patch): boolean requires patch.value == Some(false) ensures patch.value == None { false }";
    let report = native(source, "prove", Some("absent"));
    assert_eq!(report["outcome"]["status"], "counterexample", "{report}");
    assert_eq!(
        report["outcome"]["inputs"]["patch"]["value"],
        serde_json::json!({"variant":"Some","fields":{"0":false}})
    );
}

#[test]
#[ignore = "requires Z3 on PATH"]
fn invariant_entries_are_caller_obligations_and_global_constants_are_pure() {
    let source = "const minimum = 0\nfn nonnegative(x: number): number invariant x >= minimum { x }\nfn guarded(x: number): number ensures result >= minimum { if x >= minimum { nonnegative(x) } else { minimum } }\nfn bad(x: number): number ensures result == x { nonnegative(x) }";
    let report = native(source, "prove", Some("guarded"));
    assert_eq!(report["outcome"]["status"], "proved", "{report}");
    let report = native(source, "prove", Some("bad"));
    assert_eq!(report["outcome"]["status"], "counterexample", "{report}");
    assert!(report["outcome"]["inputs"]["x"].as_i64().unwrap() < 0);
}

#[test]
#[ignore = "requires Z3 on PATH"]
fn native_baselines_preserve_outputs_with_loose_contracts() {
    let source = "fn identity(x: number): number requires x >= 0 ensures result >= 0 { x }";
    let equivalent = native_against(source, &source.replace("{ x }", "{ x + 0 }"), "identity");
    assert_eq!(equivalent["outcome"]["status"], "proved", "{equivalent}");
    let changed = native_against(source, &source.replace("{ x }", "{ 0 }"), "identity");
    assert_eq!(changed["outcome"]["status"], "counterexample", "{changed}");
    assert_eq!(changed["outcome"]["result"], 0);
    assert_eq!(
        changed["outcome"]["inputs"]["x"],
        changed["outcome"]["baselineResult"]
    );
    assert!(changed["outcome"]["baselineResult"].as_i64().unwrap() > 0);
}
