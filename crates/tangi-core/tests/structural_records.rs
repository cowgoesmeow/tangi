use std::{collections::HashMap, path::Path, process::Command};
use tangi_core::{
    checker::{self, Checker},
    codegen::Codegen,
    diagnostic::{Diagnostic, Severity},
    parser::Parser,
};

fn errors(source: &str) -> Vec<Diagnostic> {
    let program = Parser::new(source).parse_program().expect("source parses");
    Checker::new()
        .check(&program)
        .into_iter()
        .filter(|diagnostic| diagnostic.severity == Severity::Error)
        .collect()
}

fn execute(source: &str, driver: &str) -> String {
    let program = Parser::new(source).parse_program().expect("source parses");
    let (diagnostics, types, invalid, shadowed) = Checker::new().check_full(&program);
    assert!(
        !diagnostics.iter().any(|d| d.severity == Severity::Error),
        "{diagnostics:?}"
    );
    let typed = checker::lower_to_typed(program, &types, &invalid, &shadowed, &HashMap::new());
    let mut output = Codegen::new()
        .generate_mapped(&typed, Path::new("records.tg"), source)
        .code;
    output.push_str(driver);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("records.ts");
    std::fs::write(&path, &output).unwrap();
    let checked = Command::new("bun")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../node_modules/typescript/bin/tsc"))
        .args([
            "--strict",
            "--noEmit",
            "--target",
            "es2022",
            "--module",
            "esnext",
            "--moduleResolution",
            "bundler",
            "--skipLibCheck",
        ])
        .arg(&path)
        .output()
        .unwrap();
    assert!(
        checked.status.success(),
        "{}\n{}\n{output}",
        String::from_utf8_lossy(&checked.stdout),
        String::from_utf8_lossy(&checked.stderr)
    );
    let result = Command::new("node")
        .arg("--experimental-strip-types")
        .arg(&path)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}\n{output}",
        String::from_utf8_lossy(&result.stderr)
    );
    String::from_utf8(result.stdout).unwrap()
}

#[test]
fn r1_roster_control_requires_evidence_for_open_extra_fields() {
    // The old control passed check and failed generated TypeScript. An open
    // squad can carry an unrelated `members`, so this is not a safe projection.
    let diagnostics = errors(
        r#"
        type Team = { members: Array<string> } | { subteams: Array<{ members: Array<string> }> }
        fn count(team: Team): number {
            match team { { members } -> members.length, { subteams } -> subteams.length }
        }
    "#,
    );
    assert!(
        !diagnostics.is_empty(),
        "the open extra property is not known to be an array"
    );
    assert!(
        !diagnostics
            .iter()
            .any(|d| d.code.as_deref() == Some("E032")),
        "{diagnostics:?}"
    );
}

#[test]
fn required_presence_dispatch_is_ordered_inherited_and_safe_on_unknown() {
    let output = execute(
        r#"
        type Team = { members: Array<string> } | { subteams: Array<string> }
        export fn dispatch(team: Team): string {
            match team { { members: _ } -> "flat", { subteams: _ } -> "squad" }
        }
        export fn inspect(value: unknown): boolean {
            match value { { members: _ } -> true, _ -> false }
        }
    "#,
        r#"
        const inherited = Object.create({ members: [] }) as { members: string[] };
        const both = { members: [], subteams: [], extra: 7 };
        console.log(JSON.stringify([
            dispatch({ members: [] }), dispatch({ subteams: [] }), dispatch(both),
            dispatch(inherited), Object.hasOwn(inherited, "members"),
            inspect(null), inspect(3), inspect("members"), inspect({ members: undefined }),
        ]));
    "#,
    );
    assert_eq!(
        output,
        "[\"flat\",\"squad\",\"flat\",\"flat\",false,false,false,false,true]\n"
    );
}

#[test]
fn discriminants_narrow_required_payloads_without_losing_extra_data() {
    let output = execute(
        r#"
        type Team = { kind: "flat", members: Array<string> } | { kind: "squad", subteams: Array<string> }
        export fn count(team: Team): number {
            match team {
                { kind: "flat", members } -> members.length,
                { kind: "squad", subteams } -> subteams.length,
            }
        }
        export fn edit(team: Team): Team { { ...team } }
    "#,
        r#"
        const flat = { kind: "flat" as const, members: ["a", "b"], extra: 9 };
        const squad = { kind: "squad" as const, subteams: ["x"], extra: 10 };
        console.log(JSON.stringify([count(flat), count(squad), Object.keys(edit(flat)), Object.keys(edit(squad))]));
    "#,
    );
    assert_eq!(
        output,
        "[2,1,[\"kind\",\"members\",\"extra\"],[\"kind\",\"subteams\",\"extra\"]]\n"
    );
}

#[test]
fn optional_and_missing_properties_do_not_prove_exhaustiveness() {
    for source in [
        "type Row = { members: Option<Array<string>> }\nfn inspect(value: Row): number { match value { { members: _ } -> 1 } }",
        "type Row = { subteams: Array<string> }\nfn inspect(value: Row): number { match value { { members: _ } -> 1 } }",
        "type Row = { tag: boolean }\nfn inspect(value: Row): number { match value { { tag: true } -> 1 } }",
    ] {
        let diagnostics = errors(source);
        assert!(
            diagnostics
                .iter()
                .any(|d| d.code.as_deref() == Some("E039") || d.message.contains("non-exhaustive")),
            "{source}: {diagnostics:?}"
        );
    }
}

#[test]
fn spread_unions_do_not_invent_fields_or_generic_identity() {
    for source in [
        "type Team = { members: Array<string> } | { subteams: Array<string> }\nfn invalid(team: Team): { members: Array<string>, subteams: Array<string> } { { ...team } }",
        "fn invalid<T>(value: T): T { { ...value } }",
        "fn invalid(value: { id: number } | null) { { ...value } }",
    ] {
        let diagnostics = errors(source);
        assert!(!diagnostics.is_empty(), "{source}");
    }
}

#[test]
fn distributed_spreads_preserve_own_enumerables_symbols_getters_and_overwrites() {
    let output = execute(
        r#"
        type Team = { members: Array<string> } | { subteams: Array<string> }
        export fn update(first: () -> Team, second: () -> { label: string }, next: () -> string) {
            { ...first(), ...second(), label: next() }
        }
    "#,
        r#"
        const trace: string[] = [];
        const token = Symbol("token");
        const source = Object.create({ inherited: 1 });
        Object.defineProperties(source, {
            members: { enumerable: true, get() { trace.push("members"); return ["a"]; } },
            extra: { enumerable: true, get() { trace.push("extra"); return 8; } },
            hidden: { enumerable: false, value: 9 },
            [token]: { enumerable: true, get() { trace.push("symbol"); return 10; } },
        });
        const result = update(() => { trace.push("first"); return source; },
            () => { trace.push("second"); return { label: "old" }; },
            () => { trace.push("next"); return "new"; });
        const dynamic = result as unknown as Record<PropertyKey, unknown>;
        console.log(JSON.stringify([trace, Object.keys(result), dynamic.extra, dynamic[token],
            Object.hasOwn(result, "hidden"), Object.hasOwn(result, "inherited"), result.label,
            Object.getPrototypeOf(result) === Object.prototype]));
    "#,
    );
    assert_eq!(
        output,
        "[[\"first\",\"members\",\"extra\",\"symbol\",\"second\",\"next\"],[\"members\",\"extra\",\"label\"],8,10,false,false,\"new\",true]\n"
    );
}

#[test]
fn structural_reachability_respects_guards_and_open_shapes() {
    let diagnostics = errors(
        "type Row = { id: number }\nfn inspect(value: Row): number { match value { { id: _ } -> 1, { id: _ } -> 2 } }",
    );
    assert!(
        diagnostics
            .iter()
            .any(|d| d.message.contains("unreachable record pattern")),
        "{diagnostics:?}"
    );
    for source in [
        "type Row = { id: number }\nfn inspect(value: Row): number { match value { { id: _ } when false -> 1, { id: _ } -> 2 } }",
        "type Team = { members: Array<string> } | { subteams: Array<string> }\nfn inspect(value: Team): number { match value { { members: _ } -> 1, { subteams: _ } -> 2 } }",
        "type Row = { id: Option<number> }\nfn inspect(value: Row): number { match value { { id: _ } -> 1, _ -> 2 } }",
    ] {
        let diagnostics = errors(source);
        assert!(diagnostics.is_empty(), "{source}: {diagnostics:?}");
    }
}

#[test]
fn independent_union_spreads_keep_each_alternative_and_field_correlation() {
    let output = execute(
        r#"
        type Team = { members: Array<string> } | { subteams: Array<string> }
        type Status = { tag: "ready", value: number } | { tag: "failed", value: string }
        export fn copy(status: Status): Status { { ...status } }
        export fn combine(team: Team, status: Status) { { ...team, ...status } }
    "#,
        r#"
        const ready = copy({ tag: "ready", value: 3 });
        const failed = copy({ tag: "failed", value: "bad" });
        const results = [
            combine({ members: [] }, ready), combine({ members: [] }, failed),
            combine({ subteams: [] }, ready), combine({ subteams: [] }, failed),
        ];
        console.log(JSON.stringify(results.map(value => [Object.keys(value), value.tag, value.value])));
    "#,
    );
    assert_eq!(
        output,
        "[[[\"members\",\"tag\",\"value\"],\"ready\",3],[[\"members\",\"tag\",\"value\"],\"failed\",\"bad\"],[[\"subteams\",\"tag\",\"value\"],\"ready\",3],[[\"subteams\",\"tag\",\"value\"],\"failed\",\"bad\"]]\n"
    );
}

#[test]
fn named_constructors_require_fields_from_every_spread_alternative() {
    let diagnostics = errors(
        r#"
        struct Target { id: number }
        type Source = { id: number, left: string } | { id: number, right: boolean }
        fn project(source: Source): Target { Target { ...source } }
    "#,
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    for source in [
        "struct Target { id: number }\ntype Source = { id: number } | { label: string }\nfn project(source: Source): Target { Target { ...source } }",
        "struct Target { id: number }\ntype Source = { id: number } | { id: string }\nfn project(source: Source): Target { Target { ...source } }",
    ] {
        let diagnostics = errors(source);
        assert!(!diagnostics.is_empty(), "{source}");
    }
}

#[test]
fn nested_constructor_and_discriminant_patterns_keep_payload_evidence() {
    let output = execute(
        r#"
        export enum Bag { Some(number), Missing }
        export struct Row { bag: Bag }
        type Choice = { kind: "full", value: number } | { kind: "text", value: string }
        export struct Nested { state: Choice }
        export fn direct(row: Row): number {
            match row { { bag: Some(value) } -> value + 1, { bag: Missing } -> 0 }
        }
        export fn wrapped(row: Option<Row>): number {
            match row { Some({ bag: Some(value) }) -> value + 2, Some({ bag: Missing }) -> 0, None -> -1 }
        }
        export fn nested(row: Nested): number {
            match row {
                { state: { kind: "full", value } } -> value,
                { state: { kind: "text", value } } -> value.length,
            }
        }
    "#,
        r#"
        const full = { bag: { __tag: "Some" as const, value: 4 } };
        const empty = { bag: { __tag: "Missing" as const } };
        console.log(JSON.stringify([
            direct(full), direct(empty), wrapped(full), wrapped(empty), wrapped(undefined),
            nested({ state: { kind: "full", value: 7 } }),
            nested({ state: { kind: "text", value: "abc" } }),
        ]));
    "#,
    );
    assert_eq!(output, "[5,0,6,0,-1,7,3]\n");
}

#[cfg(feature = "native")]
#[test]
fn check_file_keeps_optional_fields_on_lifted_union_results() {
    use tangi_core::build::PackageCompiler;

    let root = tempfile::tempdir().unwrap();
    std::fs::write(
        root.path().join("tsconfig.json"),
        r#"{"compilerOptions":{"strict":true,"types":[]}}"#,
    )
    .unwrap();
    std::fs::write(
        root.path().join("types.tg"),
        r#"
        export type Outcome = { kind: "ok", count: number }
            | { kind: "missing", label: Option<string> }
        export type Service = { run: (boolean) -> Promise<Outcome> }
    "#,
    )
    .unwrap();
    let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
    for (name, body) in [
        (
            "branch",
            r#"
            export fn choose(flag: boolean): Outcome {
                const outcome: Outcome = if flag {
                    const value: Outcome = { kind: "missing", label: None }
                    value
                } else {
                    const value: Outcome = { kind: "missing", label: Some("seen") }
                    value
                }
                outcome
            }
        "#,
        ),
        (
            "handler",
            r#"
            export fn create(wait: () -> Promise<number>): Service {
                { run: (flag: boolean) => {
                    const count = wait() |> await
                    const outcome: Outcome = if flag {
                        const value: Outcome = { kind: "missing", label: None }
                        value
                    } else {
                        try {
                            if count > 0 {
                                const value: Outcome = { kind: "ok", count }
                                value
                            } else {
                                const value: Outcome = { kind: "missing", label: Some("seen") }
                                value
                            }
                        } catch (error) {
                            const value: Outcome = { kind: "ok", count: 0 }
                            value
                        }
                    }
                    outcome
                } }
            }
        "#,
        ),
    ] {
        let imports = if name == "branch" {
            "Outcome"
        } else {
            "Outcome, Service"
        };
        let source = format!("import {{ {imports} }} from \"./types\"\n{body}");
        let diagnostics = compiler.check_file(&root.path().join(format!("{name}.tg")), &source);
        assert!(
            !diagnostics.iter().any(|d| d.severity == Severity::Error),
            "{name}: {diagnostics:?}"
        );
    }
}
