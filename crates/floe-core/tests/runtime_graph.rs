use floe_core::{
    environment::Config,
    parser::Parser,
    resolve::{ResolveCache, TsconfigPaths, runtime},
};
use std::{fs, path::Path};
#[path = "runtime_graph/default_helpers.rs"]
mod default_helpers;

fn fixture(files: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("package.json"), "{}").unwrap();
    fs::write(
        dir.path().join("floe.jsonc"),
        r#"{"environments":{"browser":"browser","node":"node"}}"#,
    )
    .unwrap();
    for (name, source) in files {
        let path = dir.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, source).unwrap();
    }
    dir
}

fn check(dir: &Path, source: &str) -> Vec<floe_core::diagnostic::Diagnostic> {
    let config = Config::load(dir).unwrap().unwrap();
    let environment = config
        .environments
        .iter()
        .find(|env| env.name == "browser")
        .unwrap();
    let program = Parser::new(source).parse_program().unwrap();
    runtime::diagnostics(
        &dir.join("main.browser.fl"),
        &program,
        &TsconfigPaths::default(),
        &config,
        environment,
        &mut ResolveCache::new(),
        |_| None,
    )
}

#[test]
fn shortest_chain_reaches_transitive_suffix_through_reexports() {
    let dir = fixture(&[
        ("long.fl", "import \"./middle\"\n"),
        ("middle.fl", "import \"./only.node\"\n"),
        ("short.fl", "export { value } from \"./only.node\"\n"),
        ("only.node.fl", "export const value = 1\n"),
    ]);
    let errors = check(dir.path(), "import \"./long\"\nimport \"./short\"\n");
    let error = errors
        .iter()
        .find(|error| error.message.contains("is unavailable"))
        .unwrap();
    assert!(error.message.contains("short.fl"));
    assert!(!error.message.contains("middle.fl"));
}

#[test]
fn foreign_side_effects_expose_transitive_builtins() {
    let dir = fixture(&[
        ("bridge.ts", "import './nested.js';"),
        ("nested.js", "import 'node:fs';"),
    ]);
    let errors = check(dir.path(), "import \"./bridge.ts\"\n");
    assert!(
        errors
            .iter()
            .any(|error| error.message.contains("node:fs") && error.message.contains("nested.js"))
    );
}

#[test]
fn browser_can_import_a_portable_library_but_not_its_node_dependencies() {
    let dir = fixture(&[
        ("lib/package.json", "{}"),
        ("lib/floe.jsonc", r#"{"runtime":"es"}"#),
        ("lib/index.fl", "export const value = 1\n"),
    ]);
    assert!(check(dir.path(), "import \"./lib/index\"\n").is_empty());
    fs::write(dir.path().join("lib/index.fl"), "import \"node:fs\"\n").unwrap();
    assert!(
        check(dir.path(), "import \"./lib/index\"\n")
            .iter()
            .any(|d| d.message.contains("node:fs"))
    );
}

#[test]
fn unconfigured_producer_is_not_forbidden() {
    let dir = fixture(&[
        ("producer/package.json", "{}"),
        ("producer/helper.fl", "export const value = 1\n"),
    ]);
    assert!(check(dir.path(), "import \"./producer/helper\"\n").is_empty());
}

#[test]
fn overlays_participate_in_foreign_runtime_closure() {
    let dir = fixture(&[("bridge.ts", "export const value = 1;")]);
    let config = Config::load(dir.path()).unwrap().unwrap();
    let environment = config
        .environments
        .iter()
        .find(|env| env.name == "browser")
        .unwrap();
    let program = Parser::new("import \"./bridge.ts\"\n")
        .parse_program()
        .unwrap();
    let bridge = dir.path().join("bridge.ts").canonicalize().unwrap();
    let errors = runtime::diagnostics(
        &dir.path().join("main.browser.fl"),
        &program,
        &TsconfigPaths::default(),
        &config,
        environment,
        &mut ResolveCache::new(),
        |path| (path == bridge).then_some("import 'node:fs';"),
    );
    assert!(errors.iter().any(|error| error.message.contains("node:fs")));
}

#[test]
fn opaque_dynamic_imports_are_not_claimed_safe() {
    let dir = fixture(&[("bridge.ts", "const path = './other.js'; import(path);")]);
    let errors = check(dir.path(), "import \"./bridge.ts\"\n");
    assert!(
        errors.iter().any(|d| d.message.contains("computed dynamic")
            && d.severity == floe_core::diagnostic::Severity::Warning),
        "{errors:?}"
    );
}

#[test]
fn opaque_packages_warn_but_uninstalled_dependencies_fail() {
    let dir = fixture(&[
        (
            "node_modules/lib/package.json",
            r#"{"name":"lib","types":"./index.d.ts"}"#,
        ),
        ("node_modules/lib/index.d.ts", "export {};"),
    ]);
    let diagnostics = check(dir.path(), "import \"lib\"\nimport \"missing-lib\"\n");
    assert!(
        diagnostics
            .iter()
            .any(|d| d.code.as_deref() == Some("W_RUNTIME") && d.message.contains("lib")),
        "{diagnostics:?}"
    );
    assert!(
        diagnostics
            .iter()
            .any(|d| d.severity == floe_core::diagnostic::Severity::Error
                && d.message.contains("missing-lib")),
        "{diagnostics:?}"
    );
}

#[test]
fn erased_type_import_does_not_make_an_incompatible_runtime_edge() {
    let dir = fixture(&[("only.node.fl", "export type Shape = { value: number }\n")]);
    let errors = check(
        dir.path(),
        "import { Shape } from \"./only.node\"\ntypealias Local = Shape\n",
    );
    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
fn foreign_cycles_do_not_hide_runtime_failures() {
    let dir = fixture(&[
        ("a.ts", "import './b.js';"),
        ("b.js", "import './a.ts'; import 'node:fs';"),
    ]);
    let errors = check(dir.path(), "import \"./a.ts\"\n");
    assert!(errors.iter().any(|error| error.message.contains("node:fs")));
}
