use super::*;

fn put(root: &Path, path: &str, text: &str) {
    let path = root.join(path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}
fn names(config: &Config, path: &Path) -> Vec<String> {
    config
        .select(path)
        .unwrap()
        .iter()
        .map(|env| env.name.clone())
        .collect()
}

#[test]
fn single_runtime_jsonc_and_explicit_extras() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    put(root, "package.json", "{}");
    put(
        root,
        "tsconfig.json",
        r#"{"compilerOptions":{"types":["bun"],"lib":["dom"]}}"#,
    );
    put(
        root,
        "floe.jsonc",
        r#"{
        // Profiles are explicit, even with Bun installed.
        "runtime": "node",
        "types": ["node", "./globals.d.ts",],
        "conditions": ["development",],
    }"#,
    );
    let config = Config::load(root).unwrap().unwrap();
    let env = &config.environments[0];
    assert_eq!(env.name, "node");
    assert_eq!(env.runtime, Runtime::Node);
    assert_eq!(env.conditions, ["development"]);
    assert_eq!(
        env.types,
        [
            "node".to_owned(),
            root.join("globals.d.ts").to_string_lossy().into_owned()
        ]
    );
    assert_eq!(names(&config, &root.join("unsaved.fl")), ["node"]);
    assert!(inputs(root).contains(&root.join("globals.d.ts")));
}

#[test]
fn discovery_stops_at_nearest_package_and_ignores_json() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    put(root, "package.json", "{}");
    put(root, "floe.jsonc", r#"{"runtime":"bun"}"#);
    put(root, "packages/child/package.json", "{}");
    put(root, "packages/child/floe.json", r#"{"runtime":"browser"}"#);
    std::fs::create_dir_all(root.join("packages/child/src")).unwrap();
    assert!(
        Config::load(&root.join("packages/child/src"))
            .unwrap()
            .is_none()
    );
    let config = Config::load(root).unwrap().unwrap();
    assert!(
        config
            .select(&root.join("packages/child/src/new.fl"))
            .unwrap_err()
            .contains("nested package")
    );
    let watched = inputs(&root.join("packages/child/src"));
    assert!(watched.contains(&root.join("packages/child/floe.jsonc")));
    assert!(!watched.contains(&root.join("floe.jsonc")));
}

#[test]
fn inheritance_merges_named_environments_and_resolves_local_types_at_origin() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    put(
        root,
        "base/base.jsonc",
        r#"{
        "types":["./base.d.ts"], "conditions":["base"],
        "environments":{"server":{"runtime":"node","types":["node"],"include":["old/**"]},"client":"browser"}
    }"#,
    );
    put(root, "app/package.json", "{}");
    put(
        root,
        "app/floe.jsonc",
        r#"{
        "extends":"../base/base.jsonc", "conditions":["dev"],
        "environments":{"server":{"runtime":"bun","types":["./extra.d.ts"],"include":["api/**"]}}
    }"#,
    );
    let config = Config::load(&root.join("app")).unwrap().unwrap();
    let server = config
        .environments
        .iter()
        .find(|env| env.name == "server")
        .unwrap();
    assert_eq!(server.runtime, Runtime::Bun);
    assert_eq!(server.conditions, ["dev"]);
    assert_eq!(
        server.types,
        [
            root.join("base/base.d.ts").to_string_lossy().into_owned(),
            root.join("app/extra.d.ts").to_string_lossy().into_owned()
        ]
    );
    assert_eq!(names(&config, &root.join("app/api/new.fl")), ["server"]);
    assert_eq!(
        names(&config, &root.join("app/old/new.fl")),
        ["server", "client"]
    );
    let watched = inputs(&root.join("app"));
    assert!(watched.contains(&root.join("base/base.jsonc")));
    assert!(watched.contains(&root.join("base/base.d.ts")));
}

#[test]
fn inheritance_errors_and_missing_inputs_are_actionable() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    put(root, "package.json", "{}");
    put(
        root,
        "floe.jsonc",
        r#"{"extends":"./missing.jsonc","types":["./missing.d.ts"]}"#,
    );
    assert!(Config::load(root).unwrap_err().contains("missing.jsonc"));
    assert!(inputs(root).contains(&root.join("missing.jsonc")));
    assert!(inputs(root).contains(&root.join("missing.d.ts")));
    put(root, "missing.jsonc", r#"{"extends":"./floe.jsonc"}"#);
    assert!(Config::load(root).unwrap_err().contains("cycle"));
    put(root, "floe.jsonc", r#"{"extends":"some-package"}"#);
    assert!(Config::load(root).unwrap_err().contains("explicit"));
}

#[test]
fn classification_suffix_include_shared_and_rename() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    put(root, "package.json", "{}");
    put(
        root,
        "floe.jsonc",
        r#"{"environments":{"server":{"runtime":"node","include":["api/**/*.fl"]},"client":{"runtime":"browser","include":["ui/**"]}}}"#,
    );
    let config = Config::load(root).unwrap().unwrap();
    assert_eq!(names(&config, &root.join("api/new.fl")), ["server"]);
    assert_eq!(names(&config, &root.join("new.server.fl")), ["server"]);
    assert_eq!(names(&config, &root.join("new.client.fl")), ["client"]);
    assert_eq!(names(&config, &root.join("new.fl")), ["server", "client"]);
    assert!(
        config
            .select(&root.join("ui/new.server.fl"))
            .unwrap_err()
            .contains("conflicting")
    );
    assert!(
        config
            .select(&root.join("../outside.fl"))
            .unwrap_err()
            .contains("outside")
    );
}

#[test]
fn overlapping_include_patterns_do_not_silently_pick_an_environment() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    put(
        root,
        "floe.jsonc",
        r#"{"environments":{"a":{"runtime":"es","include":["src/**"]},"b":{"runtime":"browser","include":["**/*.fl"]}}}"#,
    );
    let config = Config::load(root).unwrap().unwrap();
    let error = config.select(&root.join("src/new.fl")).unwrap_err();
    assert!(error.contains("ambiguous") && error.contains("a, b"));
}

#[test]
fn malformed_and_conflicting_settings_are_rejected() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    put(root, "package.json", "{}");
    for (text, message) in [
        (
            r#"{"runtime":"node","environments":{"web":"browser"}}"#,
            "conflict",
        ),
        (r#"{"runtime":"deno"}"#, "runtime"),
        (r#"{"runtime":"es","unknown":true}"#, "unknown"),
        (r#"{"environments":{}}"#, "nonempty"),
        (r#"{"environments":{"bad.name":"es"}}"#, "name"),
        (
            r#"{"environments":{"a":{"runtime":"es","include":["../**"]}}}"#,
            "package-relative",
        ),
        (
            r#"{"environments":{"a":{"runtime":"es","include":["["]}}}"#,
            "include",
        ),
        (
            r#"{"runtime":"es","types":["/tmp/globals.d.ts"]}"#,
            "explicit relative",
        ),
        (
            r#"{"runtime":"es","types":["./not-a-declaration.ts"]}"#,
            ".d.ts",
        ),
        (r#"{"runtime":"node","runtime":"bun"}"#, "duplicate"),
        (
            r#"{"environments":{"server":"node","server":"bun"}}"#,
            "duplicate",
        ),
        (r#"{"runtime":"es",,"types":[]}"#, "invalid"),
    ] {
        put(root, "floe.jsonc", text);
        assert!(
            Config::load(root).unwrap_err().contains(message),
            "expected {message} for {text}"
        );
    }
}

#[test]
fn shorthand_environment_can_inherit_object_extras() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    put(
        root,
        "base.jsonc",
        r#"{"environments":{"server":"node","client":"browser"}}"#,
    );
    put(
        root,
        "floe.jsonc",
        r#"{"extends":"./base.jsonc","environments":{"server":{"conditions":["development"]}}}"#,
    );
    let config = Config::load(root).unwrap().unwrap();
    let server = config
        .environments
        .iter()
        .find(|env| env.name == "server")
        .unwrap();
    assert_eq!(server.runtime, Runtime::Node);
    assert_eq!(server.conditions, ["development"]);
    put(
        root,
        "floe.jsonc",
        r#"{"extends":"./base.jsonc","runtime":"bun"}"#,
    );
    assert!(Config::load(root).unwrap_err().contains("conflict"));
}

#[test]
fn unconfigured_package_does_not_infer_runtime_from_types_or_package_manager() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    put(
        root,
        "package.json",
        r#"{"packageManager":"bun@1.2.0","dependencies":{"@types/bun":"latest"}}"#,
    );
    put(
        root,
        "tsconfig.json",
        r#"{"compilerOptions":{"types":["bun"]}}"#,
    );
    assert!(Config::load(root).unwrap().is_none());
}

#[cfg(unix)]
#[test]
fn inheritance_cycles_through_symlink_aliases_are_detected() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    put(root, "floe.jsonc", r#"{"extends":"./alias/floe.jsonc"}"#);
    std::os::unix::fs::symlink(root, root.join("alias")).unwrap();
    assert!(Config::load(root).unwrap_err().contains("cycle"));
}
