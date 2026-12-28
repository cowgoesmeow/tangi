#![cfg(feature = "native")]

use floe_core::build::PackageCompiler;
use std::{fs, process::Command};

fn execute(source: &str, driver: &str) -> String {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let file = root.join("main.fl");
    fs::write(&file, source).unwrap();
    let compiled = PackageCompiler::new(root.to_owned()).in_revision().compile_file(&file, source.into());
    assert!(!compiled.has_errors(), "{:?}", compiled.diagnostics);
    let program = root.join("main.ts");
    fs::write(&program, format!("{}\n{driver}", compiled.code)).unwrap();
    let run = Command::new("bun").arg(program).output().unwrap();
    assert!(run.status.success(), "{}\n{}", String::from_utf8_lossy(&run.stderr), compiled.code);
    compiled.code
}

#[test]
fn terminal_throws_do_not_create_a_function_frame() {
    let code = execute("export fn fail(): number { unreachable }", r#"
let message;
try { fail() } catch (e) { message = e.message }
if (message !== 'unreachable') throw Error('missing throw');
"#);
    assert!(code.contains("throw new Error") && !code.contains("=>"), "{code}");
}
