#![cfg(feature = "native")]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use tangi_core::interop::native::Project;

fn put(root: &Path, path: &str, text: &str) {
    let path = root.join(path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn emit(
    root: &Path,
    inputs: &[(&str, &str, &str)],
    javascript: bool,
) -> Result<BTreeMap<PathBuf, String>, String> {
    let sources = inputs
        .iter()
        .map(|(ts, _, code)| (PathBuf::from(ts), (*code).to_owned()))
        .collect();
    let originals = inputs
        .iter()
        .map(|(ts, tg, _)| (PathBuf::from(ts), PathBuf::from(tg)))
        .collect();
    Project::open(root)?.emit_configured(&sources, &originals, javascript)
}

#[test]
fn original_tangi_include_selects_browser_for_renamed_ts_input() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    put(root, "package.json", "{}");
    put(
        root,
        "tangi.jsonc",
        r#"{"environments":{"web":{"runtime":"browser","include":["ui/*.tg"]},"core":"es"}}"#,
    );
    std::fs::create_dir_all(root.join("ui")).unwrap();
    let outputs = emit(
        root,
        &[(
            "generated.tsx",
            "ui/view.tg",
            "export const element = document.createElement('div');",
        )],
        true,
    )
    .unwrap();
    assert!(outputs[Path::new("generated.d.ts")].contains("HTMLDivElement"));
    assert!(outputs[Path::new("generated.js")].contains("document.createElement"));
    assert!(outputs.contains_key(Path::new("generated.js.map")));
}

#[test]
fn shared_declarations_reject_condition_dependent_public_types() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    put(root, "package.json", "{}");
    put(
        root,
        "tangi.jsonc",
        r#"{"environments":{"web":"browser","core":"es"}}"#,
    );
    put(
        root,
        "node_modules/choice/package.json",
        r#"{"name":"choice","exports":{"browser":"./browser.d.ts","default":"./default.d.ts"}}"#,
    );
    put(
        root,
        "node_modules/choice/browser.d.ts",
        "export declare const value: 'browser';",
    );
    put(
        root,
        "node_modules/choice/default.d.ts",
        "export declare const value: 'default';",
    );
    let error = emit(
        root,
        &[(
            "shared.ts",
            "shared.tg",
            "import { value } from 'choice'; export const selected = value;",
        )],
        false,
    )
    .unwrap_err();
    assert!(
        error.contains("incompatible shared output shared.d.ts"),
        "{error}"
    );
    assert!(error.contains("web") && error.contains("core"), "{error}");
}

#[test]
fn identical_shared_outputs_are_published_once() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    put(root, "package.json", "{}");
    put(
        root,
        "tangi.jsonc",
        r#"{"environments":{"web":"browser","core":"es"}}"#,
    );
    let outputs = emit(
        root,
        &[("shared.ts", "shared.tg", "export const answer = 42;")],
        true,
    )
    .unwrap();
    assert!(outputs[Path::new("shared.d.ts")].contains("answer = 42"));
    assert!(outputs[Path::new("shared.js")].contains("answer = 42"));
}

#[test]
fn target_ambient_declarations_do_not_leak_into_shared_or_other_targets() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    put(root, "package.json", "{}");
    put(
        root,
        "tangi.jsonc",
        r#"{"environments":{"web":{"runtime":"browser","types":["./web.d.ts"]},"core":"es"}}"#,
    );
    put(root, "web.d.ts", "declare const webOnly: string;");
    let error = emit(
        root,
        &[
            ("web.ts", "entry.web.tg", "export const web = webOnly;"),
            ("core.ts", "entry.core.tg", "export const core = webOnly;"),
        ],
        true,
    )
    .unwrap_err();
    assert!(error.contains("webOnly"), "{error}");
    let error = emit(
        root,
        &[(
            "shared.ts",
            "shared.tg",
            "export const shared = document.title;",
        )],
        true,
    )
    .unwrap_err();
    assert!(error.contains("document"), "{error}");
}

#[test]
fn explicit_custom_conditions_select_declaration_branch() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    put(root, "package.json", "{}");
    put(
        root,
        "tangi.jsonc",
        r#"{"runtime":"es","conditions":["development"]}"#,
    );
    put(
        root,
        "node_modules/choice/package.json",
        r#"{"name":"choice","exports":{"development":"./dev.d.ts","default":"./prod.d.ts"}}"#,
    );
    put(
        root,
        "node_modules/choice/dev.d.ts",
        "export declare const value: 'dev';",
    );
    put(
        root,
        "node_modules/choice/prod.d.ts",
        "export declare const value: 'prod';",
    );
    let outputs = emit(
        root,
        &[(
            "main.ts",
            "main.tg",
            "import { value } from 'choice'; export const selected = value;",
        )],
        false,
    )
    .unwrap();
    assert!(outputs[Path::new("main.d.ts")].contains("\"dev\""));
}

#[test]
fn absent_tangi_config_preserves_unconfigured_emit() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    put(root, "package.json", "{}");
    let sources = BTreeMap::from([(
        PathBuf::from("main.ts"),
        "export const answer = 42;".to_owned(),
    )]);
    let expected = Project::open(root).unwrap().emit(&sources, false).unwrap();
    let actual = Project::open(root)
        .unwrap()
        .emit_configured(&sources, &BTreeMap::new(), false)
        .unwrap();
    assert_eq!(actual, expected);
}
