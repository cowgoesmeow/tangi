use std::collections::HashMap;
use std::process::Command;
use tangi_core::checker::{self, Checker};
use tangi_core::codegen::Codegen;
use tangi_core::diagnostic::Severity;
use tangi_core::parser::Parser;

fn errors(source: &str) -> Vec<tangi_core::diagnostic::Diagnostic> {
    let program = Parser::new(source).parse_program().expect("source parses");
    Checker::new()
        .check(&program)
        .into_iter()
        .filter(|diagnostic| diagnostic.severity == Severity::Error)
        .collect()
}

fn run(source: &str, driver: &str) -> String {
    let program = Parser::new(source).parse_program().expect("source parses");
    let (diagnostics, types, invalid, shadowed) = Checker::new().check_full(&program);
    assert!(
        !diagnostics.iter().any(|d| d.severity == Severity::Error),
        "{diagnostics:?}"
    );
    let typed = checker::lower_to_typed(program, &types, &invalid, &shadowed, &HashMap::new());
    let mut output = Codegen::new()
        .generate_mapped(&typed, std::path::Path::new("spread.tg"), source)
        .code;
    output.push_str(driver);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("spread.ts");
    std::fs::write(&path, &output).unwrap();
    let result = Command::new("node")
        .arg("--experimental-strip-types")
        .arg(path)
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
fn filter_map_does_not_shadow_user_bindings() {
    let output = run(
        r#"
export fn twice(xs: Array<number>): Array<number> {
    xs |> Array.filterMap(($mapped: number) => if $mapped > 0 { Some($mapped * 2) } else { None })
}
"#,
        "console.log(JSON.stringify(twice([-1, 0, 3])));",
    );
    assert_eq!(output, "[6]\n");
}

#[test]
fn narrow_updates_read_discarded_getters_before_overrides_and_keep_only_declared_keys() {
    let output = run(
        r#"
export struct Row { value: number, label: string }
export fn update(row: Row, next: () -> number): Row { Row { ...row, value: next() } }
export fn even(xs: Array<number>): Array<number> {
    xs |> Array.filterMap((n: number) => if n % 2 == 0 { Some(n * 3) } else { None })
}
export fn user(path: string): string {
    match path { "/{user}/{post}" -> user, _ -> "missing" }
}
"#,
        r#"
const log = [];
const result = update({
    get label() { log.push("label"); return "ok"; },
    get extra() { log.push("extra"); return "secret"; },
    get value() { log.push("value"); return 0; },
}, () => { log.push("next"); return 1; });
const untouched = { value: 0, label: "old" };
const edited = update(untouched, () => { untouched.label = "new"; return 2; });
if (edited.label !== "old" || edited.value !== 2) throw Error("snapshot order");
const numbers = even([0, -2, 1, 4]);
if (numbers.join() !== "0,-6,12") throw Error("numeric filter dropped zero");
console.log(JSON.stringify([log, result, even([0,1,2]), user("/ann/7"), user("/ann")]));
"#,
    );
    assert_eq!(
        output,
        "[[\"label\",\"extra\",\"value\",\"next\"],{\"value\":1,\"label\":\"ok\"},[0,6],\"ann\",\"missing\"]\n"
    );
}

#[test]
fn multiple_spreads_project_shallowly_in_order_and_evaluate_sources_once() {
    let source = r#"
export struct Wide { id: number, name: string, secret: string, nested: { visible: number, hidden: number } }
export struct Public { id: number, name: string, nested: { visible: number } }
export fn project(first: () -> Wide, second: () -> Wide): Public {
    Public { ...first(), ...second(), name: "explicit" }
}
export fn anonymous(first: () -> Wide, second: () -> Wide) {
    { ...first(), ...second(), name: "explicit" }
}
"#;
    let output = run(
        source,
        r#"
const trace: string[] = [];
const nested = { visible: 3, hidden: 4 };
const first = () => { trace.push("first"); return { id: 1, name: "first", secret: "one", nested }; };
const second = () => { trace.push("second"); return { id: 2, name: "second", secret: "two", nested }; };
const projected = project(first, second);
console.log(JSON.stringify([trace, Object.keys(projected).sort(), projected.id, projected.name, projected.nested === nested, projected.nested.hidden]));
trace.length = 0;
const plain = anonymous(first, second);
console.log(JSON.stringify([trace, plain.secret, plain.id, plain.name]));
"#,
    );
    assert_eq!(
        output,
        "[[\"first\",\"second\"],[\"id\",\"name\",\"nested\"],2,\"explicit\",true,4]\n[[\"first\",\"second\"],\"two\",2,\"explicit\"]\n"
    );
}

#[test]
fn defaults_apply_only_to_fields_absent_after_composition() {
    let output = run(
        r#"
export struct Fragment { id: number }
export struct Complete { id: number, label: string = "default" }
export fn fill(value: Fragment): Complete { Complete { ...value } }
export fn preserve(value: Complete): Complete { Complete { ...value } }
"#,
        r#"
console.log(fill({ id: 1 }).label);
const explicit = preserve({ id: 2, label: undefined as any });
console.log(Object.hasOwn(explicit, "label"), explicit.label === undefined);
"#,
    );
    assert_eq!(output, "default\ntrue true\n");
}

#[test]
fn composition_checks_required_fields_and_final_field_types() {
    let diagnostics = errors(
        "struct Target { id: number, label: string }\nconst partial = { id: 1 }\nconst bad = Target { ...partial }",
    );
    assert!(
        diagnostics
            .iter()
            .any(|d| d.message.contains("missing required field `label`")),
        "{diagnostics:?}"
    );
    let diagnostics = errors(
        "struct Target { id: number }\nconst first = { id: 1 }\nconst second = { id: \"wrong\" }\nconst bad = Target { ...first, ...second }",
    );
    assert!(
        diagnostics.iter().any(|d| d.message.contains("field `id`")),
        "{diagnostics:?}"
    );
    assert!(errors("struct Target { id: number }\nconst first = { id: \"wrong\" }\nconst second = { id: 2 }\nconst good = Target { ...first, ...second }").is_empty());
}

#[test]
fn duplicate_explicit_fields_and_overwritten_initializers_are_diagnosed() {
    let diagnostics = errors("struct Row { id: number }\nconst bad = Row { id: 1, id: 2 }");
    assert!(
        diagnostics
            .iter()
            .any(|d| d.message.contains("duplicate explicit field `id`")),
        "{diagnostics:?}"
    );
    let diagnostics = errors(
        "struct Row { id: number }\nconst source = { id: 2 }\nconst bad = Row { id: 1, ...source }",
    );
    assert!(
        diagnostics
            .iter()
            .any(|d| d.message.contains("overwritten by a later spread")),
        "{diagnostics:?}"
    );
}

#[test]
fn formatting_preserves_interspersed_spreads_and_complex_operands() {
    let source = "const value=Row{...load(),id:1,...other(),name:\"last\"}\nconst plain={...load(),name:\"last\"}";
    let formatted = tangi_core::formatter::format(source).expect("format valid spread syntax");
    let program = Parser::new(&formatted)
        .parse_program()
        .expect("formatted source parses");
    assert_eq!(program.items.len(), 2);
    let first = formatted.find("...load()").unwrap();
    let field = formatted.find("id: 1").unwrap();
    let second = formatted.find("...other()").unwrap();
    assert!(first < field && field < second, "{formatted}");
    assert_eq!(
        tangi_core::formatter::format(&formatted).unwrap(),
        formatted
    );
}
