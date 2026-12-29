use tangi_core::environment::{Environment, Runtime};
use tangi_core::interop::packages::runtime_diagnostics;
use tangi_core::parser::Parser;

fn environment(runtime: Runtime) -> Environment {
    Environment {
        name: runtime.as_str().into(),
        runtime,
        types: vec!["node".into(), "bun".into()],
        conditions: Vec::new(),
        files: Vec::new(),
    }
}

#[test]
fn declarations_do_not_authorize_node_or_bun_modules() {
    for runtime in [Runtime::Es, Runtime::Browser, Runtime::Worker] {
        for module in ["node:fs", "fs", "fs/promises", "bun", "bun:sqlite"] {
            let source = format!(
                "import trusted {{ value }} from \"{module}\"\nexport const result = value\n"
            );
            let program = Parser::new(&source).parse_program().unwrap();
            let diagnostics = runtime_diagnostics(&program, &environment(runtime));
            assert_eq!(diagnostics.len(), 1, "{runtime:?}: {module}");
            assert_eq!(diagnostics[0].code.as_deref(), Some("E_RUNTIME"));
            assert!(diagnostics[0].message.contains(module));
        }
    }
}

#[test]
fn node_cannot_import_bun_but_bun_can_import_node() {
    let source = "import trusted { value } from \"bun:sqlite\"\nimport trusted { other } from \"node:fs\"\nexport const first = value\nexport const second = other\n";
    let program = Parser::new(source).parse_program().unwrap();
    let node = runtime_diagnostics(&program, &environment(Runtime::Node));
    assert_eq!(node.len(), 1);
    assert!(node[0].message.contains("bun:sqlite"));
    assert!(runtime_diagnostics(&program, &environment(Runtime::Bun)).is_empty());
}

#[test]
fn reexports_obey_the_same_runtime_policy_as_imports() {
    let program = Parser::new("export { readFileSync } from \"node:fs\"\n")
        .parse_program()
        .unwrap();
    let diagnostics = runtime_diagnostics(&program, &environment(Runtime::Browser));
    assert_eq!(diagnostics.len(), 1);
    assert!(diagnostics[0].message.contains("node:fs"));
    assert!(runtime_diagnostics(&program, &environment(Runtime::Node)).is_empty());
}

#[test]
fn ordinary_packages_are_not_confused_with_runtime_modules() {
    let program = Parser::new("import trusted { value } from \"bun-plugin\"\nimport trusted { other } from \"@scope/fs\"\nexport const first = value\nexport const second = other\n")
        .parse_program().unwrap();
    assert!(runtime_diagnostics(&program, &environment(Runtime::Browser)).is_empty());
}

#[test]
fn erased_imports_do_not_require_the_runtime() {
    let program = Parser::new("import trusted { Stats } from \"node:fs\"\nexport fn identity(value: Stats): Stats { value }\n")
        .parse_program().unwrap();
    assert!(runtime_diagnostics(&program, &environment(Runtime::Browser)).is_empty());
}

#[cfg(unix)]
#[test]
fn linked_packages_select_the_target_export_without_a_build() {
    use std::{fs, os::unix::fs::symlink};
    use tangi_core::resolve::workspace::resolve_configured;
    let root = tempfile::tempdir().unwrap();
    let package = root.path().join("linked");
    fs::create_dir_all(&package).unwrap();
    fs::create_dir_all(root.path().join("node_modules")).unwrap();
    fs::write(
        package.join("browser.ts"),
        "export const value = 'browser';",
    )
    .unwrap();
    fs::write(package.join("node.ts"), "export const value = 'node';").unwrap();
    fs::write(
        package.join("package.json"),
        r#"{"exports":{".":{"browser":"./browser.ts","node":"./node.ts"}}}"#,
    )
    .unwrap();
    symlink(&package, root.path().join("node_modules/linked")).unwrap();
    for target in ["browser", "node"] {
        let conditions = vec![target.into(), "import".into()];
        assert_eq!(
            resolve_configured(root.path(), "linked", &conditions).unwrap(),
            Some(package.join(format!("{target}.ts")).canonicalize().unwrap())
        );
    }
    assert!(resolve_configured(root.path(), "linked", &["worker".into()]).is_err());
}

#[cfg(feature = "native")]
#[test]
fn configured_declarations_override_tsconfig_conditions() {
    use std::fs;
    use tangi_core::interop::package_exports::find_package_dts_configured;
    let root = tempfile::tempdir().unwrap();
    let package = root.path().join("node_modules/conditional");
    fs::create_dir_all(&package).unwrap();
    fs::write(
        root.path().join("tsconfig.json"),
        r#"{"compilerOptions":{"moduleResolution":"bundler","customConditions":["node"]}}"#,
    )
    .unwrap();
    fs::write(package.join("package.json"),
        r#"{"exports":{".":{"browser":{"types":"./browser.d.ts"},"node":{"types":"./node.d.ts"}}}}"#).unwrap();
    fs::write(
        package.join("browser.d.ts"),
        "export declare const target: 'browser';",
    )
    .unwrap();
    fs::write(
        package.join("node.d.ts"),
        "export declare const target: 'node';",
    )
    .unwrap();
    for target in ["browser", "node"] {
        assert_eq!(
            find_package_dts_configured(root.path(), "conditional", &[target.into()]),
            Some(package.join(format!("{target}.d.ts"))),
        );
    }
}

#[cfg(unix)]
#[test]
fn matching_exports_follow_manifest_order_not_condition_list_order() {
    use std::{fs, os::unix::fs::symlink};
    use tangi_core::resolve::workspace::resolve_configured;
    let root = tempfile::tempdir().unwrap();
    let package = root.path().join("linked");
    fs::create_dir_all(&package).unwrap();
    fs::create_dir_all(root.path().join("node_modules")).unwrap();
    fs::write(package.join("node.ts"), "export const target = 'node';").unwrap();
    fs::write(
        package.join("default.ts"),
        "export const target = 'default';",
    )
    .unwrap();
    fs::write(
        package.join("package.json"),
        r#"{"exports":{".":{"node":"./node.ts","default":"./default.ts"}}}"#,
    )
    .unwrap();
    symlink(&package, root.path().join("node_modules/linked")).unwrap();
    assert_eq!(
        resolve_configured(root.path(), "linked", &["default".into(), "node".into()]).unwrap(),
        Some(package.join("node.ts").canonicalize().unwrap()),
    );
}
