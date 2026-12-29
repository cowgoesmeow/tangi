use std::{collections::HashMap, process::Command};
use tangi_core::{
    checker::{self, Checker},
    codegen::Codegen,
    parser::Parser,
};

#[test]
fn emitted_simplification_preserves_evaluation_failure_and_maps() {
    let source = "struct Patch { name: Settable<string> = Unchanged }\n\
export fn patch(next: () -> Settable<string>) { Patch { name: next() } }\n\
export fn twice(next: () -> Settable<string>) { [Patch { name: next() }, Patch { name: next() }] }\n\
export fn broken() { Patch { name: todo } }\n\
export fn numbers(xs: Array<number>) { Array.filterMap(xs, (n) => Some(n)) }\n\
export fn strings(xs: Array<string>, $tangiFilterMap0: number) { Array.filterMap(xs, (s) => Some(s)) }\n";
    let program = Parser::new(source).parse_program().unwrap();
    let (diagnostics, types, invalid, shadowed) = Checker::new().check_full(&program);
    assert!(
        !diagnostics
            .iter()
            .any(|d| d.severity == tangi_core::diagnostic::Severity::Error),
        "{diagnostics:?}"
    );
    let typed = checker::lower_to_typed(program, &types, &invalid, &shadowed, &HashMap::new());
    let output =
        Codegen::new().generate_mapped(&typed, std::path::Path::new("simplified.tg"), source);
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    assert_eq!(output.code.matches("function $tangiFilterMap").count(), 1);
    assert!(!output.code.contains("function<T>(v:"));
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("fixture.ts");
    std::fs::write(&file, &output.code).unwrap();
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
        .expect("TypeScript must be available");
    assert!(
        checked.status.success(),
        "{}{}",
        String::from_utf8_lossy(&checked.stdout),
        String::from_utf8_lossy(&checked.stderr)
    );
    std::fs::write(&file, format!("{}\n{}", output.code, r#"
function assert(value: boolean, message: string) { if (!value) throw Error(message); }
let calls = 0;
assert(!Object.hasOwn(patch(() => { calls++; return undefined; }), 'name'), 'omitted');
assert(calls === 1, 'evaluation count');
for (const value of [null, '', 'hello']) {
  const result = patch(() => value);
  assert(Object.hasOwn(result, 'name') && result.name === value, 'present value');
}
const pair = twice(() => String(++calls));
assert(pair[0].name === '2' && pair[1].name === '3', 'left to right');
const sentinel = Error('sentinel');
try { patch(() => { throw sentinel; }); throw Error('did not throw'); }
catch (error) { assert(error === sentinel, 'exception identity'); }
// Reentry must not overwrite an outer capture before it is consumed.
const outer = patch(() => { patch(() => 'inner'); return 'outer'; });
assert(outer.name === 'outer', 'reentry');
assert(JSON.stringify(numbers([0, 1, 2])) === '[0,1,2]', 'numbers');
assert(JSON.stringify(strings(['', 'x'], 42)) === '["","x"]', 'strings with shadowing parameter');
try { broken(); throw Error('did not throw'); }
catch (error) {
  assert(error instanceof Error && error.message === 'not implemented', 'failure');
  if (typeof Bun === 'undefined') {
    assert(String((error as Error).stack).includes('simplified.tg:4:'), String((error as Error).stack));
  } else {
    // Bun's direct TS runner currently ignores the input inline map.
    assert(String((error as Error).stack).includes('fixture.ts:'), String((error as Error).stack));
  }
}
"#)).unwrap();
    for runtime in ["node", "bun"] {
        let mut command = Command::new(runtime);
        if runtime == "node" {
            command.args(["--experimental-strip-types", "--enable-source-maps"]);
        }
        let result = command
            .arg(&file)
            .output()
            .expect("Node and Bun must be available");
        assert!(
            result.status.success(),
            "{runtime}: {}\n{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
    }
}
