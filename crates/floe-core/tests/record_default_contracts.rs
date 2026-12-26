#![cfg(feature = "native")]

use floe_core::build::PackageCompiler;
use std::{fs, process::Command};

#[test]
fn cyclic_default_initializers_are_diagnostic_without_construction() {
    let root = tempfile::tempdir().unwrap();
    let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
    for (name, source) in [
        ("self", "export type Node = { child: Node = Node {} }"),
        (
            "mutual",
            "type Left = { right: Right = Right {} }\nexport type Right = { left: Left = Left {} }",
        ),
        (
            "alias",
            "export type Node = { child: Option<Node> = Some(Alias {}) }\ntypealias Alias = Node",
        ),
    ] {
        let output = compiler.compile_file(&root.path().join(format!("{name}.fl")), source.into());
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
        root.path().join("left.fl"),
        "const seed = 7\nexport type Left = { count: number = seed }",
    )
    .unwrap();
    fs::write(
        root.path().join("right.fl"),
        "const seed = 8\nexport type Right = { count: number = seed }",
    )
    .unwrap();
    let source = "import { Left } from \"./left\"\nimport { Right } from \"./right\"\ntypealias Both = Left & Right\nconst value = Both {}";
    let output = PackageCompiler::new(root.path().to_owned())
        .in_revision()
        .compile_file(&root.path().join("main.fl"), source.into());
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
            "export type Left = { note: Settable<string> = Unchanged }",
        ),
        (
            "right",
            "export type Right = { note: Settable<string> = Unchanged }",
        ),
        (
            "producer",
            "const seed = 7\nexport type Tree = { children: Array<Tree>, count: number = seed }",
        ),
        ("barrel", "export { Tree as Forwarded } from \"./producer\""),
        (
            "main",
            r#"
import { Tree as Renamed } from "./producer"
import { Forwarded as Again } from "./barrel"
import { Left } from "./left"
import { Right } from "./right"
typealias Combined = Left & Right
export const omitted = Combined {}
const seed = 900
typealias Both = Renamed & Again
export const direct = Renamed { children: [] }
export const forwarded = Again { children: [] }
export const intersected = Both { children: [] }
type Node = { child: Option<Node> = Some(Node { child: None }) }
export const terminated = Node {}
"#,
        ),
    ];
    for (name, source) in files {
        fs::write(root.join(format!("{name}.fl")), source).unwrap();
    }
    let compiler = PackageCompiler::new(root.to_owned()).in_revision();
    for (name, source) in files {
        let output = compiler.compile_file(&root.join(format!("{name}.fl")), source.into());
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
