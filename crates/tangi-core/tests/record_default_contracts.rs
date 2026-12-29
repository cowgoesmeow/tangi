#![cfg(feature = "native")]

use std::{fs, process::Command};
use tangi_core::build::PackageCompiler;

#[test]
fn cyclic_default_initializers_are_diagnostic_without_construction() {
    let root = tempfile::tempdir().unwrap();
    let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
    for (name, source) in [
        ("self", "export struct Node { child: Node = Node {} }"),
        (
            "mutual",
            "struct Left { right: Right = Right {} }\nexport struct Right { left: Left = Left {} }",
        ),
        (
            "alias",
            "export struct Node { child: Option<Node> = Some(Alias {}) }\ntype Alias = Node",
        ),
    ] {
        let output = compiler.compile_file(&root.path().join(format!("{name}.tg")), source.into());
        assert!(
            output
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.message.contains("cyclic default initializer")),
            "{name}: {:?}",
            output.diagnostics
        );
    }
}

#[test]
fn identically_spelled_private_defaults_from_different_producers_conflict() {
    let root = tempfile::tempdir().unwrap();
    fs::write(
        root.path().join("left.tg"),
        "const seed = 7\nexport struct Left { count: number = seed }",
    )
    .unwrap();
    fs::write(
        root.path().join("right.tg"),
        "const seed = 8\nexport struct Right { count: number = seed }",
    )
    .unwrap();
    let source = "import { Left } from \"./left\"\nimport { Right } from \"./right\"\ntype Both = Left & Right\nconst value = Both {}";
    let output = PackageCompiler::new(root.path().to_owned())
        .in_revision()
        .compile_file(&root.path().join("main.tg"), source.into());
    assert!(
        output.diagnostics.iter().any(|diagnostic| diagnostic
            .message
            .contains("conflicting defaults for field `count`")),
        "{:?}",
        output.diagnostics
    );
}

#[test]
fn recursive_records_keep_scoped_defaults_and_explicit_termination() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let files = [
        (
            "left",
            "export struct Left { note: Settable<string> = Unchanged }",
        ),
        (
            "right",
            "export struct Right { note: Settable<string> = Unchanged }",
        ),
        (
            "producer",
            "const seed = 7\nexport struct Tree { children: Array<Tree>, count: number = seed }",
        ),
        ("barrel", "export { Tree as Forwarded } from \"./producer\""),
        (
            "main",
            r#"
import { Tree as Renamed } from "./producer"
import { Forwarded as Again } from "./barrel"
import { Left } from "./left"
import { Right } from "./right"
type Combined = Left & Right
export const omitted = Combined {}
const seed = 900
type Both = Renamed & Again
export const direct = Renamed { children: [] }
export const forwarded = Again { children: [] }
export const intersected = Both { children: [] }
struct Node { child: Option<Node> = Some(Node { child: None }) }
export const terminated = Node {}
"#,
        ),
    ];
    for (name, source) in files {
        fs::write(root.join(format!("{name}.tg")), source).unwrap();
    }
    let compiler = PackageCompiler::new(root.to_owned()).in_revision();
    for (name, source) in files {
        let output = compiler.compile_file(&root.join(format!("{name}.tg")), source.into());
        assert!(
            !output.has_errors(),
            "{name}: {:?}\n{}",
            output.diagnostics,
            output.code
        );
        fs::write(root.join(format!("{name}.ts")), output.code).unwrap();
    }
    fs::write(root.join("driver.ts"), r#"
import { direct, forwarded, intersected, terminated, omitted } from './main.ts';
if (Object.hasOwn(omitted, 'note')) throw Error('shared Unchanged default');
for (const value of [direct, forwarded, intersected]) {
  if (value.count !== 7 || value.children.length !== 0) throw Error('recursive producer default');
}
if (!terminated.child || terminated.child.child !== undefined) throw Error('explicit recursive termination');
"#).unwrap();
    let tsc = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../node_modules/typescript/bin/tsc");
    let checked = Command::new("bun")
        .arg(tsc)
        .args([
            "--strict",
            "--exactOptionalPropertyTypes",
            "--noEmit",
            "--skipLibCheck",
            "--allowImportingTsExtensions",
            "--target",
            "ES2022",
            "--module",
            "ESNext",
            "--moduleResolution",
            "bundler",
        ])
        .arg(root.join("driver.ts"))
        .output()
        .unwrap();
    assert!(
        checked.status.success(),
        "{}{}",
        String::from_utf8_lossy(&checked.stdout),
        String::from_utf8_lossy(&checked.stderr)
    );
    let ran = Command::new("bun")
        .arg(root.join("driver.ts"))
        .output()
        .unwrap();
    assert!(
        ran.status.success(),
        "{}{}",
        String::from_utf8_lossy(&ran.stdout),
        String::from_utf8_lossy(&ran.stderr)
    );
}
