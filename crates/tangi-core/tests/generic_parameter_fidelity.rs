use tangi_core::{
    checker::{self, Checker},
    codegen::Codegen,
    diagnostic::Severity,
    parser::Parser,
};

fn errors(source: &str) -> Vec<tangi_core::diagnostic::Diagnostic> {
    let program = Parser::new(source)
        .parse_program()
        .expect("parse generic parameters");
    Checker::new()
        .check_full(&program)
        .0
        .into_iter()
        .filter(|diagnostic| diagnostic.severity == Severity::Error)
        .collect()
}

#[test]
fn defaults_apply_only_after_inference_and_substitute_previous_parameters() {
    let source = r#"
fn identity<T = string>(value: T): T { value }
fn empty<T = string, U = Array<T>>(): Array<U> { [] }
const inferred: number = identity(42)
const defaulted: Array<Array<string>> = empty()
const partial: Array<Array<number>> = empty<number>()
const explicit: Array<boolean> = empty<number, boolean>()
"#;
    assert!(errors(source).is_empty(), "{:?}", errors(source));
}

#[test]
fn defaults_do_not_override_inference_or_permit_required_trailing_parameters() {
    assert!(
        !errors(
            r#"fn identity<T = string>(value: T): T { value }
const wrong: string = identity(42)"#
        )
        .is_empty()
    );
    assert!(!errors("fn empty<T = string, U>(): Array<U> { [] }").is_empty());
}

#[test]
fn no_infer_validates_fallback_without_widening_literal_union() {
    let prefix = r#"
type Choice = OneOf<"one", "two">
fn choose<T>(choices: Array<T>, fallback: NoInfer<T>): T { fallback }
"#;
    let valid =
        format!("{prefix}\nconst selected: Choice = choose(Type.values<Choice>(), \"one\")");
    assert!(errors(&valid).is_empty(), "{:?}", errors(&valid));
    let invalid = format!("{prefix}\nconst selected = choose(Type.values<Choice>(), \"three\")");
    assert!(!errors(&invalid).is_empty());
}

#[test]
fn nested_no_infer_keeps_container_validation() {
    let prefix = "fn choose<T>(value: T, fallback: Array<NoInfer<T>>): T { value }";
    let valid = format!("{prefix}\nconst result: number = choose(1, [2])");
    assert!(errors(&valid).is_empty(), "{:?}", errors(&valid));
    assert!(!errors(&format!("{prefix}\nconst result = choose(1, [\"wrong\"]) ")).is_empty());
}

#[test]
fn structural_constraints_check_members_arguments_and_defaults() {
    let prefix =
        "type Counted = { count: number }\nfn count<T: Counted>(value: T): number { value.count }";
    let valid = format!("{prefix}\nconst result: number = count({{ count: 3 }})");
    assert!(errors(&valid).is_empty(), "{:?}", errors(&valid));
    assert!(
        !errors(&format!(
            "{prefix}\nconst result = count({{ count: \"wrong\" }})"
        ))
        .is_empty()
    );
    assert!(
        !errors(
            "type Counted = { count: number }\nfn empty<T: Counted = string>(): Array<T> { [] }"
        )
        .is_empty()
    );
}

#[test]
fn defaults_and_filtered_reflection_preserve_strict_consumer_types() {
    let source = r#"
export type Scope = OneOf<"read", "write">
export fn empty<T = string, U = Array<T>>(): Array<U> { [] }
export fn canonical(raw: Array<unknown>, allow: boolean): Array<Scope> | null {
    if !allow { null } else {
        Array.filter(Type.values<Scope>(), (scope) => Array.any(raw, (value) => value == scope))
    }
}
"#;
    let program = Parser::new(source).parse_program().unwrap();
    let (diagnostics, types, invalid, shadowed) = Checker::new().check_full(&program);
    assert!(
        diagnostics.iter().all(|d| d.severity != Severity::Error),
        "{diagnostics:?}"
    );
    let typed = checker::lower_to_typed(program, &types, &invalid, &shadowed, &Default::default());
    let generated = Codegen::new().preview_lowering(&typed);
    assert!(
        generated.diagnostics.is_empty(),
        "{:?}",
        generated.diagnostics
    );
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("consumer.ts");
    std::fs::write(&path, format!("{}\nconst defaulted = empty();\nconst defaults: string[][] = defaulted;\nconst partial: number[][] = empty<number>();\nconst scopes: Scope[] | null = canonical(['read'], true);\n// @ts-expect-error defaults are not numeric\nconst wrong: number[][] = defaulted;\nvoid [defaults, partial, scopes, wrong];", generated.code)).unwrap();
    let tsc = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../node_modules/typescript/bin/tsc");
    let result = std::process::Command::new("bun")
        .arg(tsc)
        .args([
            "--strict",
            "--noEmit",
            "--skipLibCheck",
            "--target",
            "ES2023",
        ])
        .arg(path)
        .output()
        .expect("TypeScript required");
    assert!(
        result.status.success(),
        "{}{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
}
