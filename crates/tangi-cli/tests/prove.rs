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
