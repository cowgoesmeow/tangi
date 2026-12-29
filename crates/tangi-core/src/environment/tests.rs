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

#[cfg(windows)]
#[test]
fn canonical_and_editor_paths_have_the_same_package_identity() {
    for (canonical, editor) in [
        (r"\\?\C:\app\main.tg", r"C:\app\main.tg"),
        (r"\\?\UNC\server\share\main.tg", r"\\server\share\main.tg"),
    ] {
        assert_eq!(absolute(Path::new(canonical)), Path::new(editor));
    }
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
        "tangi.jsonc",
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
    assert_eq!(names(&config, &root.join("unsaved.tg")), ["node"]);
    assert!(inputs(root).contains(&root.join("globals.d.ts")));
}

#[test]
fn discovery_stops_at_nearest_package_and_ignores_json() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    put(root, "package.json", "{}");
    put(root, "tangi.jsonc", r#"{"runtime":"bun"}"#);
    put(root, "packages/child/package.json", "{}");
    put(
        root,
        "packages/child/tangi.json",
        r#"{"runtime":"browser"}"#,
    );
    std::fs::create_dir_all(root.join("packages/child/src")).unwrap();
    assert!(
        Config::load(&root.join("packages/child/src"))
            .unwrap()
            .is_none()
    );
    let config = Config::load(root).unwrap().unwrap();
    assert!(
        config
            .select(&root.join("packages/child/src/new.tg"))
            .unwrap_err()
            .contains("nested package")
    );
    let watched = inputs(&root.join("packages/child/src"));
    assert!(watched.contains(&root.join("packages/child/tangi.jsonc")));
    assert!(!watched.contains(&root.join("tangi.jsonc")));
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
        "app/tangi.jsonc",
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
    assert_eq!(names(&config, &root.join("app/api/new.tg")), ["server"]);
    assert_eq!(
        names(&config, &root.join("app/old/new.tg")),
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
        "tangi.jsonc",
        r#"{"extends":"./missing.jsonc","types":["./missing.d.ts"]}"#,
    );
    assert!(Config::load(root).unwrap_err().contains("missing.jsonc"));
    assert!(inputs(root).contains(&root.join("missing.jsonc")));
    assert!(inputs(root).contains(&root.join("missing.d.ts")));
    put(root, "missing.jsonc", r#"{"extends":"./tangi.jsonc"}"#);
    assert!(Config::load(root).unwrap_err().contains("cycle"));
    put(root, "tangi.jsonc", r#"{"extends":"some-package"}"#);
    assert!(Config::load(root).unwrap_err().contains("explicit"));
}

#[test]
fn classification_suffix_include_shared_and_rename() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    put(root, "package.json", "{}");
    put(
        root,
        "tangi.jsonc",
        r#"{"environments":{"server":{"runtime":"node","include":["api/**/*.tg"]},"client":{"runtime":"browser","include":["ui/**"]}}}"#,
    );
    let config = Config::load(root).unwrap().unwrap();
    assert_eq!(names(&config, &root.join("api/new.tg")), ["server"]);
    assert_eq!(names(&config, &root.join("new.server.tg")), ["server"]);
    assert_eq!(names(&config, &root.join("new.client.tg")), ["client"]);
    assert_eq!(names(&config, &root.join("new.tg")), ["server", "client"]);
    assert!(
        config
            .select(&root.join("ui/new.server.tg"))
            .unwrap_err()
            .contains("conflicting")
    );
    assert!(
        config
            .select(&root.join("../outside.tg"))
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
        "tangi.jsonc",
        r#"{"environments":{"a":{"runtime":"es","include":["src/**"]},"b":{"runtime":"browser","include":["**/*.tg"]}}}"#,
    );
    let config = Config::load(root).unwrap().unwrap();
    let error = config.select(&root.join("src/new.tg")).unwrap_err();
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
        put(root, "tangi.jsonc", text);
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
        "tangi.jsonc",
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
        "tangi.jsonc",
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
    put(root, "tangi.jsonc", r#"{"extends":"./alias/tangi.jsonc"}"#);
    std::os::unix::fs::symlink(root, root.join("alias")).unwrap();
    assert!(Config::load(root).unwrap_err().contains("cycle"));
}

#[test]
fn static_tangi_config_inherits_and_tracks_actual_path() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    put(root, "package.json", "{}");
    put(
        root,
        "base.jsonc",
        r#"{"conditions":["inherited"],"types":["./base.d.ts"]}"#,
    );
    put(
        root,
        "tangi.config.tg",
        r#"
import { defineConfig } from "tangi/config"
const target = "browser"
const includes = ["ui/**"]
const client = {runtime: target, include: includes}
const config = defineConfig({extends: "./base.jsonc", environments: {client: client}})
export default config
"#,
    );
    put(root, "ui/main.tg", "const answer = 42");
    let path = root.join("tangi.config.tg");
    let config = Config::load(&root.join("ui/main.tg")).unwrap().unwrap();
    assert_eq!(config.path, path);
    assert_eq!(config.environments[0].runtime, Runtime::Browser);
    assert_eq!(config.environments[0].conditions, ["inherited"]);
    assert_eq!(names(&config, &root.join("ui/main.tg")), ["client"]);
    assert_eq!(crate::find_project_dir(&root.join("ui/main.tg")), root);
    let tracked = inputs(root);
    for name in ["tangi.config.tg", "tangi.jsonc", "base.jsonc", "base.d.ts"] {
        assert!(tracked.contains(&root.join(name)), "{name}");
    }
    put(root, "tangi.jsonc", r#"{"runtime":"node"}"#);
    let selected = Config::load(root).unwrap().unwrap();
    assert_eq!(selected.path, path);
    assert_eq!(selected.environments[0].runtime, Runtime::Browser);
    std::fs::remove_file(path).unwrap();
    assert_eq!(
        Config::load(root).unwrap().unwrap().environments[0].runtime,
        Runtime::Node
    );
}

#[test]
fn static_config_validation_uses_supplied_text_and_rejects_execution() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("tangi.config.tg");
    std::fs::write(&path, "invalid disk contents").unwrap();
    let wrap = |value: &str| {
        format!(
            "import {{ defineConfig }} from \"tangi/config\"\nconst config = defineConfig({value})\nexport default config\n"
        )
    };
    validate_source(&path, &wrap("{runtime: \"browser\"}")).unwrap();
    for record in [
        "{runtime: compute()}",
        "{runtime: \"browser\" + \"\"}",
        "{runtime: unknown}",
        "{runtime: \"browser\", runtime: \"node\"}",
        "{runtime: \"unsupported\"}",
        "{runtime: \"browser\", extra: \"no\"}",
        "{runtime: \"browser\", types: [\"../wrong.ts\"]}",
        "{runtime: \"browser\", extends: \"package\"}",
    ] {
        assert!(validate_source(&path, &wrap(record)).is_err(), "{record}");
    }
    assert!(
        validate_source(
            &path,
            &format!("{}\ncompute()", wrap("{runtime: \"browser\"}"))
        )
        .is_err()
    );
    assert!(is_config_file(&path));
    assert!(!is_config_file(Path::new("other.config.tg")));
    assert!(!is_config_file(Path::new("tangi.config.ts")));
}

#[test]
fn repeated_constants_cannot_expand_without_bound() {
    let root = tempfile::tempdir().unwrap();
    let mut source =
        String::from("import { defineConfig } from \"tangi/config\"\nconst x0 = \"x\"\n");
    for n in 0..24 {
        source.push_str(&format!("const x{} = [x{n}, x{n}]\n", n + 1));
    }
    source.push_str("const config = defineConfig({runtime: \"es\"})\nexport default config\n");
    assert!(
        validate_source(&root.path().join("tangi.config.tg"), &source)
            .unwrap_err()
            .contains("expands")
    );
}

#[test]
fn special_config_obeys_package_boundaries_and_ignores_typescript() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    put(
        root,
        "tangi.config.tg",
        "import { defineConfig } from \"tangi/config\"\nconst config = defineConfig({runtime: \"bun\"})\nexport default config",
    );
    put(root, "nested/package.json", "{}");
    put(
        root,
        "nested/tangi.config.ts",
        "throw new Error('never execute')",
    );
    assert!(Config::load(&root.join("nested")).unwrap().is_none());
    assert!(inputs(&root.join("nested")).contains(&root.join("nested/tangi.config.tg")));
    assert!(!inputs(&root.join("nested")).contains(&root.join("tangi.config.tg")));
}
