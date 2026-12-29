use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn command(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_tangi"))
        .current_dir(root)
        .args(args)
        .output()
        .unwrap()
}
fn success(root: &Path, args: &[&str]) -> Value {
    let output = command(root, args);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}
fn fixture() -> tempfile::TempDir {
    // Inherit only the development TypeScript compiler, not a consumer runtime.
    let workspace = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    let temp = tempfile::Builder::new()
        .prefix(".navigation-test-")
        .tempdir_in(workspace)
        .unwrap();
    fs::create_dir(temp.path().join("src")).unwrap();
    fs::write(temp.path().join("package.json"), "{\"type\":\"module\"}").unwrap();
    fs::write(
        temp.path().join("src/math.tg"),
        "export fn twice(n: number): number { n * 2 }\ntest \"double café\" { assert twice(2) == 4 }\n",
    )
    .unwrap();
    fs::write(
        temp.path().join("src/bridge.ts"),
        "export { twice as renamed } from './math.tg';\n",
    )
    .unwrap();
    fs::write(temp.path().join("src/app.tsx"), "import { renamed as double } from './bridge.js';\nexport const value = double(2);\nfunction unrelated(double: (n: number) => number) { return double(3); }\n").unwrap();
    let build = command(temp.path(), &["build"]);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    temp
}

#[test]
fn navigation_follows_aliases_and_excludes_shadowed_uses() {
    let temp = fixture();
    let root = temp.path();
    let definition = success(root, &["navigate", "definition", "src/app.tsx", "2", "22"]);
    assert!(
        definition[0]["path"]
            .as_str()
            .unwrap()
            .ends_with("src/math.tg")
    );
    assert_eq!(definition[0]["row"], 1);
    let references = success(root, &["navigate", "references", "src/math.tg", "1", "11"]);
    let app: Vec<_> = references
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["path"].as_str().unwrap().ends_with("app.tsx"))
        .collect();
    assert!(app.iter().any(|r| r["row"] == 2));
    assert!(
        !app.iter().any(|r| r["row"] == 3),
        "shadowed local is not a Tangi reference"
    );
    let generated = success(root, &["navigate", "generated", "src/math.tg", "1", "11"]);
    assert!(generated[0]["path"].as_str().unwrap().contains(".tangi/"));
    assert!(generated[0]["text"].as_str().unwrap().contains("twice"));
    fs::write(
        root.join("src/math.tg"),
        "export fn twice(n: number): number { n * 3 }\ntest \"double café\" { assert twice(2) == 4 }\n",
    )
    .unwrap();
    let stale = command(root, &["navigate", "definition", "src/app.tsx", "2", "22"]);
    assert!(!stale.status.success());
    assert!(String::from_utf8_lossy(&stale.stderr).contains("Stale build"));
}

#[test]
fn navigation_rejects_modified_generated_implementation() {
    let temp = fixture();
    let generated = success(
        temp.path(),
        &["navigate", "generated", "src/math.tg", "1", "11"],
    );
    let path = PathBuf::from(generated[0]["path"].as_str().unwrap());
    let mut code = fs::read_to_string(&path).unwrap();
    code.push_str("\n// unsanctioned generated edit\n");
    fs::write(path, code).unwrap();
    let output = command(
        temp.path(),
        &["navigate", "generated", "src/math.tg", "1", "11"],
    );
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("modified"));
}

#[test]
fn navigation_neovim_commands_and_dirty_buffer_guard() {
    let temp = fixture();
    let editor = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../editors/neovim")
        .canonicalize()
        .unwrap();
    let lua = format!(
        r#"
vim.opt.rtp:append({editor})
vim.g.tangi_executable = {executable}
local warnings = {{}}
vim.notify = function(message) warnings[#warnings+1] = message end
vim.cmd('runtime plugin/tangi_navigation.lua')
vim.keymap.set('n', 'gd', ':echo "existing TS LSP mapping"<CR>')
local previous = vim.fn.maparg('gd', 'n')
vim.cmd('edit src/app.tsx')
vim.bo.filetype = 'typescriptreact'
vim.api.nvim_win_set_cursor(0, {{2, 22}})
vim.cmd('TangiDefinition')
assert(vim.wait(10000, function() return vim.api.nvim_buf_get_name(0):match('/src/math.tg$') ~= nil end), table.concat(warnings, '\n'))
assert(vim.fn.maparg('gd', 'n') == previous, 'TypeScript navigation mapping changed')
vim.bo.filetype = 'tangi'
vim.api.nvim_win_set_cursor(0, {{1, 11}})
vim.cmd('TangiReferences')
assert(vim.wait(10000, function() return #vim.fn.getqflist() > 0 end), table.concat(warnings, '\n'))
vim.cmd('cclose')
vim.cmd('edit src/math.tg')
vim.bo.filetype = 'tangi'
vim.api.nvim_win_set_cursor(0, {{1, 11}})
vim.cmd('TangiGenerated')
assert(vim.wait(10000, function() return vim.api.nvim_buf_get_name(0):find('/.tangi/', 1, true) ~= nil end), table.concat(warnings, '\n'))
vim.cmd('edit src/math.tg')
vim.bo.filetype = 'tangi'
vim.api.nvim_buf_set_lines(0, -1, -1, false, {{'// unsaved'}})
vim.cmd('TangiGenerated')
assert(warnings[#warnings]:find('save modified project buffers', 1, true), 'unsaved edit was not rejected')
assert(vim.api.nvim_buf_get_name(0):match('/src/math.tg$'))
vim.cmd('qa!')
"#,
        editor = serde_json::to_string(&editor).unwrap(),
        executable = serde_json::to_string(env!("CARGO_BIN_EXE_tangi")).unwrap()
    );
    let script = temp.path().join("navigation.lua");
    fs::write(&script, lua).unwrap();
    let output = Command::new("nvim")
        .args(["--headless", "-u", "NONE", "-i", "NONE", "-l"])
        .arg(script)
        .current_dir(temp.path())
        .output()
        .expect("Neovim is required for editor navigation qualification");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn navigation_crosses_workspace_packages_and_configured_output() {
    let temp = fixture();
    let root = temp.path();
    fs::remove_dir_all(root.join("src")).unwrap();
    fs::remove_dir_all(root.join(".tangi")).unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"type":"module","workspaces":["packages/*"]}"#,
    )
    .unwrap();
    fs::write(
        root.join("tsconfig.json"),
        r#"{"compilerOptions":{"baseUrl":".","paths":{"@math":["packages/math/lib/math.tg"]}}}"#,
    )
    .unwrap();
    fs::create_dir_all(root.join("packages/math/lib")).unwrap();
    fs::create_dir_all(root.join("packages/app/src")).unwrap();
    fs::write(
        root.join("packages/math/package.json"),
        r#"{"name":"@fixture/math","type":"module","tangi":{"source":"lib","outDir":"generated"}}"#,
    )
    .unwrap();
    fs::write(
        root.join("packages/app/package.json"),
        r#"{"name":"@fixture/app","type":"module"}"#,
    )
    .unwrap();
    fs::write(
        root.join("packages/math/lib/math.tg"),
        "export fn twice(n: number): number { n * 2 }\n",
    )
    .unwrap();
    fs::write(
        root.join("packages/app/src/app.ts"),
        "import { twice as double } from '@math';\nexport const value = double(2);\n",
    )
    .unwrap();
    let build = command(&root.join("packages/math"), &["build"]);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let definition = success(
        &root.join("packages/app"),
        &["navigate", "definition", "src/app.ts", "2", "22"],
    );
    assert!(
        definition[0]["path"]
            .as_str()
            .unwrap()
            .ends_with("packages/math/lib/math.tg")
    );
    let references = success(
        &root.join("packages/math"),
        &["navigate", "references", "lib/math.tg", "1", "11"],
    );
    assert!(references.as_array().unwrap().iter().any(|r| {
        r["path"]
            .as_str()
            .unwrap()
            .ends_with("packages/app/src/app.ts")
            && r["row"] == 2
    }));
    let generated = success(
        &root.join("packages/math"),
        &["navigate", "generated", "lib/math.tg", "1", "11"],
    );
    assert!(
        generated[0]["path"]
            .as_str()
            .unwrap()
            .contains("/generated/")
    );
}

#[test]
fn navigation_default_export_and_namespace_imports() {
    let temp = fixture();
    let root = temp.path();
    fs::write(
        root.join("src/math.tg"),
        "export fn twice(n: number): number { n * 2 }\nexport default twice\n",
    )
    .unwrap();
    fs::write(root.join("src/app.tsx"), "import double from './math.tg';\nimport * as math from './math.tg';\nexport const value = double(2) + math.twice(3);\n").unwrap();
    let build = command(root, &["build"]);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    for column in ["22", "38"] {
        let definition = success(
            root,
            &["navigate", "definition", "src/app.tsx", "3", column],
        );
        assert!(
            definition[0]["path"]
                .as_str()
                .unwrap()
                .ends_with("src/math.tg")
        );
    }
    let references = success(root, &["navigate", "references", "src/math.tg", "1", "11"]);
    assert!(
        references
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| r["row"] == 3)
            .count()
            >= 2
    );
}

#[test]
fn navigation_preserves_jsx_virtual_modules() {
    let temp = fixture();
    let root = temp.path();
    fs::write(
        root.join("src/Counter.tg"),
        "export fn Counter() { <button>Count</button> }\n",
    )
    .unwrap();
    fs::write(
        root.join("src/app.tsx"),
        "import { Counter } from './Counter.tg';\nexport const view = <Counter />;\n",
    )
    .unwrap();
    let build = command(root, &["build"]);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let definition = success(root, &["navigate", "definition", "src/app.tsx", "2", "22"]);
    assert!(
        definition[0]["path"]
            .as_str()
            .unwrap()
            .ends_with("src/Counter.tg")
    );
    let references = success(
        root,
        &["navigate", "references", "src/Counter.tg", "1", "11"],
    );
    assert!(
        references
            .as_array()
            .unwrap()
            .iter()
            .any(|r| { r["path"].as_str().unwrap().ends_with("src/app.tsx") && r["row"] == 2 })
    );
    let generated = success(
        root,
        &["navigate", "generated", "src/Counter.tg", "1", "11"],
    );
    assert!(generated[0]["text"].as_str().unwrap().contains("Counter"));
}

#[test]
fn navigation_prefers_native_typescript_siblings() {
    let temp = fixture();
    let root = temp.path();
    fs::write(
        root.join("src/math.ts"),
        "export const twice = (n: number) => n * 3;\n",
    )
    .unwrap();
    fs::write(
        root.join("src/app.tsx"),
        "import { twice } from './math';\nexport const value = twice(2);\n",
    )
    .unwrap();
    let output = command(root, &["navigate", "definition", "src/app.tsx", "2", "22"]);
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("not an unambiguous Tangi declaration")
    );
    let references = success(root, &["navigate", "references", "src/math.tg", "1", "11"]);
    assert!(
        !references
            .as_array()
            .unwrap()
            .iter()
            .any(|r| { r["path"].as_str().unwrap().ends_with("src/app.tsx") })
    );
}

#[test]
fn navigation_uses_each_importers_nearest_config() {
    let temp = fixture();
    let root = temp.path();
    fs::write(
        root.join("tsconfig.json"),
        r#"{"compilerOptions":{"baseUrl":".","paths":{"@math":["src/math.tg"]}}}"#,
    )
    .unwrap();
    fs::create_dir(root.join("src/nested")).unwrap();
    fs::write(
        root.join("src/nested/tsconfig.json"),
        r#"{"compilerOptions":{"baseUrl":".","paths":{"@math":["other.tg"]}}}"#,
    )
    .unwrap();
    fs::write(
        root.join("src/nested/other.tg"),
        "export fn twice(n: number): number { n * 4 }\n",
    )
    .unwrap();
    fs::write(
        root.join("src/nested/bridge.ts"),
        "export { twice } from '@math';\n",
    )
    .unwrap();
    fs::write(
        root.join("src/app.tsx"),
        "import { twice } from './nested/bridge.js';\nexport const value = twice(2);\n",
    )
    .unwrap();
    let build = command(root, &["build"]);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let definition = success(root, &["navigate", "definition", "src/app.tsx", "2", "22"]);
    assert!(
        definition[0]["path"]
            .as_str()
            .unwrap()
            .ends_with("src/nested/other.tg")
    );
    let references = success(
        root,
        &["navigate", "references", "src/nested/other.tg", "1", "11"],
    );
    assert!(
        references
            .as_array()
            .unwrap()
            .iter()
            .any(|r| { r["path"].as_str().unwrap().ends_with("src/app.tsx") && r["row"] == 2 })
    );
    let outer = success(root, &["navigate", "references", "src/math.tg", "1", "11"]);
    assert!(
        !outer
            .as_array()
            .unwrap()
            .iter()
            .any(|r| { r["path"].as_str().unwrap().ends_with("src/app.tsx") })
    );
}

#[test]
fn navigation_root_dirs_preserves_tangi_identity_and_native_precedence() {
    let temp = fixture();
    let root = temp.path();
    fs::write(
        root.join("tsconfig.json"),
        r#"{"compilerOptions":{"moduleResolution":"bundler","module":"esnext","rootDirs":["./src","./.tangi/src"]}}"#,
    )
    .unwrap();
    fs::write(
        root.join("src/app.tsx"),
        "import { twice } from './math';\nexport const value = twice(2);\n",
    )
    .unwrap();
    let definition = success(root, &["navigate", "definition", "src/app.tsx", "2", "22"]);
    assert!(
        definition[0]["path"]
            .as_str()
            .unwrap()
            .ends_with("src/math.tg")
    );
    let references = success(root, &["navigate", "references", "src/math.tg", "1", "11"]);
    assert!(
        references
            .as_array()
            .unwrap()
            .iter()
            .any(|r| { r["path"].as_str().unwrap().ends_with("src/app.tsx") && r["row"] == 2 })
    );
    fs::write(
        root.join("src/math.ts"),
        "export const twice = (n: number) => n * 3;\n",
    )
    .unwrap();
    let native = command(root, &["navigate", "definition", "src/app.tsx", "2", "22"]);
    assert!(!native.status.success());
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("not an unambiguous Tangi declaration")
    );
}

#[test]
fn navigation_accepts_nested_configs_with_only_tangi_inputs() {
    let temp = fixture();
    let root = temp.path();
    fs::create_dir(root.join("src/nested")).unwrap();
    fs::write(
        root.join("src/nested/tsconfig.json"),
        r#"{"compilerOptions":{"baseUrl":".","paths":{"@math":["../math.tg"]}},"include":["*.ts"]}"#,
    )
    .unwrap();
    fs::write(
        root.join("src/nested/other.tg"),
        "import { twice } from \"../math.tg\"\nexport fn quadruple(n: number): number { twice(twice(n)) }\n",
    )
    .unwrap();
    fs::write(
        root.join("src/app.tsx"),
        "import { quadruple } from './nested/other.tg';\nexport const value = quadruple(2);\n",
    )
    .unwrap();
    let build = command(root, &["build"]);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let definition = success(root, &["navigate", "definition", "src/app.tsx", "2", "22"]);
    assert!(
        definition[0]["path"]
            .as_str()
            .unwrap()
            .ends_with("src/nested/other.tg")
    );
    let references = success(
        root,
        &["navigate", "references", "src/nested/other.tg", "2", "11"],
    );
    assert!(
        references
            .as_array()
            .unwrap()
            .iter()
            .any(|r| { r["path"].as_str().unwrap().ends_with("src/app.tsx") && r["row"] == 2 })
    );
}

#[test]
fn navigation_follows_scaffolded_package_imports() {
    let temp = fixture();
    let root = temp.path();
    fs::write(
        root.join("package.json"),
        r##"{"type":"module","tangi":{"emit":"js","source":"src","outDir":"dist"},"imports":{"#tangi/*":{"types":"./dist/*.d.ts","default":"./dist/*.js"}}}"##,
    )
    .unwrap();
    fs::write(
        root.join("src/app.tsx"),
        "import { twice } from '#tangi/math';\nexport const value = twice(2);\n",
    )
    .unwrap();
    // The emitted peer rewrites './leaf' to './leaf.js'. Freshness must use the disk text.
    fs::write(root.join("src/leaf.ts"), "export const value = 2;\n").unwrap();
    fs::write(
        root.join("src/peer.ts"),
        "export { value } from './leaf';\n",
    )
    .unwrap();
    fs::write(
        root.join("src/other.tg"),
        "import trusted { value } from \"./peer\"\nexport fn read(): number { value }\n",
    )
    .unwrap();
    let build = command(root, &["build"]);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let definition = success(root, &["navigate", "definition", "src/app.tsx", "2", "22"]);
    assert!(
        definition[0]["path"]
            .as_str()
            .unwrap()
            .ends_with("src/math.tg")
    );
    let references = success(root, &["navigate", "references", "src/math.tg", "1", "11"]);
    assert!(
        references
            .as_array()
            .unwrap()
            .iter()
            .any(|r| { r["path"].as_str().unwrap().ends_with("src/app.tsx") && r["row"] == 2 })
    );
    let generated = success(root, &["navigate", "generated", "src/math.tg", "1", "11"]);
    assert!(
        generated[0]["path"]
            .as_str()
            .unwrap()
            .ends_with("dist/math.js")
    );
    let map = fs::read_to_string(root.join("dist/math.js.map")).unwrap();
    assert!(!map.contains("export fn twice"));
    fs::write(
        root.join("src/math.tg"),
        "export fn twice(n: number): number { n * 3 }\n",
    )
    .unwrap();
    let stale = command(root, &["navigate", "definition", "src/app.tsx", "2", "22"]);
    assert!(!stale.status.success());
    assert!(String::from_utf8_lossy(&stale.stderr).contains("Stale build"));
}

#[cfg(unix)]
#[test]
fn navigation_finds_tsconfig_only_project_builds() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let workspace = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    std::os::unix::fs::symlink(workspace.join("node_modules"), root.join("node_modules")).unwrap();
    fs::create_dir(root.join("src")).unwrap();
    fs::write(root.join("tsconfig.json"), r#"{"include":["src"]}"#).unwrap();
    fs::write(
        root.join("src/math.tg"),
        "export fn twice(n: number): number { n * 2 }\n",
    )
    .unwrap();
    fs::write(
        root.join("src/app.ts"),
        "import { twice } from './math.tg';\nexport const value = twice(2);\n",
    )
    .unwrap();
    let build = command(root, &["build"]);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    fs::write(
        root.join("tsconfig.json"),
        "\u{feff}{\"include\":[\"src\"]}",
    )
    .unwrap();
    let definition = success(root, &["navigate", "definition", "src/app.ts", "2", "22"]);
    assert!(
        definition[0]["path"]
            .as_str()
            .unwrap()
            .ends_with("src/math.tg")
    );
}

#[cfg(unix)]
#[test]
fn navigation_rejects_resolution_changes_between_bridge_calls() {
    use std::os::unix::fs::PermissionsExt;

    let real_node = Command::new("node")
        .args(["-p", "process.execPath"])
        .output()
        .unwrap();
    assert!(real_node.status.success());
    let real_node = String::from_utf8(real_node.stdout).unwrap();
    for (target, replacement) in [
        (
            "src/math.ts",
            "export const twice = (n: number) => n * 3;\n",
        ),
        (
            "tsconfig.json",
            r#"{"compilerOptions":{"baseUrl":".","paths":{"@math":["src/other.tg"]}}}"#,
        ),
        (
            "package.json",
            r##"{"type":"module","imports":{"#math":"./src/other.tg"}}"##,
        ),
    ] {
        let temp = fixture();
        let root = temp.path();
        fs::write(
            root.join("src/other.tg"),
            "export fn twice(n: number): number { n * 4 }\n",
        )
        .unwrap();
        let (config, app) = if target == "tsconfig.json" {
            (
                r#"{"compilerOptions":{"baseUrl":".","paths":{"@math":["src/math.tg"]}}}"#,
                "import { twice } from '@math';\nexport const value = twice(2);\n",
            )
        } else {
            (
                r#"{"compilerOptions":{"moduleResolution":"bundler","module":"esnext"}}"#,
                "import { twice } from './math';\nexport const value = twice(2);\n",
            )
        };
        fs::write(root.join("tsconfig.json"), config).unwrap();
        fs::write(root.join("src/app.tsx"), app).unwrap();
        let build = command(root, &["build"]);
        assert!(
            build.status.success(),
            "{}",
            String::from_utf8_lossy(&build.stderr)
        );
        let tools = tempfile::tempdir().unwrap();
        let wrapper = tools.path().join("node");
        fs::write(
            &wrapper,
            "#!/bin/sh\nif [ -f \"$NAV_MARKER\" ]; then\n  cp \"$NAV_REPLACEMENT\" \"$NAV_TARGET\"\nelse\n  touch \"$NAV_MARKER\"\nfi\nexec \"$NAV_NODE\" \"$@\"\n",
        )
        .unwrap();
        fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755)).unwrap();
        let replacement_path = tools.path().join("replacement");
        fs::write(&replacement_path, replacement).unwrap();
        let mut path = vec![tools.path().to_owned()];
        path.extend(std::env::split_paths(&std::env::var_os("PATH").unwrap()));
        let output = Command::new(env!("CARGO_BIN_EXE_tangi"))
            .current_dir(root)
            .args(["navigate", "definition", "src/app.tsx", "2", "22"])
            .env("PATH", std::env::join_paths(path).unwrap())
            .env("NAV_NODE", real_node.trim())
            .env("NAV_MARKER", tools.path().join("called"))
            .env("NAV_TARGET", root.join(target))
            .env("NAV_REPLACEMENT", replacement_path)
            .output()
            .unwrap();
        assert!(!output.status.success(), "{target}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("Project changed during navigation"),
            "{target}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}
