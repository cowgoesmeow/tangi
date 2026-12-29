use std::{collections::HashMap, process::Command};
use tangi_core::{
    checker::{self, Checker},
    codegen::Codegen,
    parser::Parser,
};

#[test]
fn string_captures_execute_once_per_attempt_and_remain_lexical() {
    let source = r#"
export fn route(value: string, guard: (string) -> boolean) {
    match value { "/users/{id}" when guard(id) -> id, "/users/{id}" -> id, _ -> "missing" }
}
export fn nested(value: (boolean, string)) {
    match value { (true, "/users/{id}") -> id, _ -> "missing" }
}
export fn shadow(id: string) { match id { "/users/{id}" -> id, _ -> "missing" } }
export fn expression(value: string) { ["result", match value { "/users/{id}" -> id, _ -> "missing" }] }
"#;
    let program = Parser::new(source).parse_program().unwrap();
    let (diagnostics, types, invalid, shadowed) = Checker::new().check_full(&program);
    assert!(
        !diagnostics
            .iter()
            .any(|d| d.severity == tangi_core::diagnostic::Severity::Error),
        "{diagnostics:?}"
    );
    let typed = checker::lower_to_typed(program, &types, &invalid, &shadowed, &HashMap::new());
    let output = Codegen::new().generate_mapped(&typed, std::path::Path::new("capture.tg"), source);
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("capture.ts");
    std::fs::write(&file, format!("{}\n{}", output.code, r#"
function assert(value: boolean, message: string) { if (!value) throw Error(message); }
const original = String.prototype.match;
let matches = 0;
Object.defineProperty(String.prototype, 'match', { configurable: true, writable: true,
  value: function (this: string, regex: RegExp): RegExpMatchArray | null {
    matches++;
    return original.call(this, regex);
  }
});
try {
  assert(route('/users/outer', id => { assert(id === 'outer', 'guard capture'); return true; }) === 'outer', 'first arm');
  assert(matches === 1, 'one regex on success');
  matches = 0;
  assert(route('/users/outer', () => false) === 'outer', 'false guard fallthrough');
  assert(matches === 2, 'one regex per attempted arm');
  matches = 0;
  assert(nested([false, '/users/hidden']) === 'missing' && matches === 0, 'nested short circuit');
  assert(shadow('/users/shadow') === 'shadow', 'subject shadow');
  assert(expression('/users/legacy')[1] === 'legacy', 'expression path');
  assert(route('/users/outer', () => { route('/users/inner', () => true); return true; }) === 'outer', 'reentry lexical capture');
} finally { String.prototype.match = original; }
"#)).unwrap();
    let tsc = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../node_modules/typescript/bin/tsc");
    let checked = Command::new("bun")
        .arg(tsc)
        .args([
            "--strict",
            "--skipLibCheck",
            "--noEmit",
            "--target",
            "ES2023",
            "--module",
            "esnext",
        ])
        .arg(&file)
        .output()
        .unwrap();
    assert!(
        checked.status.success(),
        "{}{}",
        String::from_utf8_lossy(&checked.stdout),
        String::from_utf8_lossy(&checked.stderr)
    );
    for runtime in ["node", "bun"] {
        let mut command = Command::new(runtime);
        if runtime == "node" {
            command.arg("--experimental-strip-types");
        }
        let output = command.arg(&file).output().unwrap();
        assert!(
            output.status.success(),
            "{runtime}: {}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
}
