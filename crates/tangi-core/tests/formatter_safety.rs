#![cfg(feature = "native")]

use tangi_core::build::PackageCompiler;

#[test]
fn private_storage_r1_control_keeps_runtime_behavior_after_formatting() {
    let source = r#"
#[class]
export struct Counter { private values: Array<number> = [] }
impl Counter {
    export fn size(self): number { self.values.length }
    export fn append(self, value: number): () {
        self.values.push(value)
        ()
    }
}
export fn counter(): Counter { Counter {} }
"#;
    let formatted = tangi_core::formatter::format_with_error(source).unwrap();
    let root = tempfile::tempdir().unwrap();
    for (name, text) in [("original", source), ("formatted", formatted.as_str())] {
        let path = root.path().join(format!("{name}.tg"));
        std::fs::write(&path, text).unwrap();
        let output = PackageCompiler::new(root.path().to_owned())
            .in_revision()
            .compile_file(&path, text.into());
        assert!(!output.has_errors(), "{name}: {:?}", output.diagnostics);
        std::fs::write(root.path().join(format!("{name}.ts")), output.code).unwrap();
    }
    let runner = root.path().join("run.ts");
    std::fs::write(
        &runner,
        r#"
import { counter as original } from './original.ts';
import { counter as formatted } from './formatted.ts';
for (const create of [original, formatted]) {
    const first = create();
    const second = create();
    if (first.size() !== 0 || second.size() !== 0) throw Error('private default');
    first.append(7);
    if (first.size() !== 1 || second.size() !== 0) throw Error('private storage identity');
    second.append(11);
    second.append(13);
    if (first.size() !== 1 || second.size() !== 2) throw Error('private storage mutation');
}
"#,
    )
    .unwrap();
    let result = std::process::Command::new("bun")
        .arg(&runner)
        .current_dir(root.path())
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
}
