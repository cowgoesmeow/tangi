use std::fs;
use std::path::Path;
use std::process::{Command, Output};

#[test]
fn review_domain_builds_with_typed_exports() {
    let tmp = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
    let root = tmp.path();
    fs::write(root.join("package.json"), "{}").unwrap();
    fs::write(
        root.join("review.tg"),
        include_str!("../src/scaffold/review.tg"),
    )
    .unwrap();
    run(root, &["build", "review.tg"], true);
    let declaration = fs::read_to_string(root.join(".tangi/review.d.tg.ts")).unwrap();
    assert!(declaration.contains("ReviewState"), "{declaration}");
    assert!(declaration.contains("ReviewAction"), "{declaration}");
    let incomplete =
        include_str!("../src/scaffold/review.tg").replace("        Reset -> Draft,\n", "");
    fs::write(root.join("review.tg"), incomplete).unwrap();
    run(root, &["check", "review.tg"], false);
}

fn run(root: &Path, args: &[&str], success: bool) -> Output {
    let output = Command::new(env!("CARGO_BIN_EXE_tangi"))
        .current_dir(root)
        .env("PATH", root)
        .args(args)
        .output()
        .unwrap();
    assert_eq!(output.status.success(), success, "{args:?}: {output:?}");
    output
}

#[test]
fn quality_scripts_compose_without_installs_or_changes_to_ignore_rules() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let path = root.join("package.json");
    let manifest = r#"{"exports":{"node":"./a.js","default":"./b.js"},"scripts":{"lint":"mine"}}"#;
    fs::write(&path, manifest).unwrap();
    for file in [".gitignore", ".prettierignore", ".eslintignore"] {
        fs::write(root.join(file), "src/vendor/\n").unwrap();
    }
    run(root, &["add", "oxfmt", "--dry-run"], true);
    assert_eq!(fs::read_to_string(&path).unwrap(), manifest);
    run(root, &["add", "oxfmt"], true);
    let first = fs::read_to_string(&path).unwrap();
    assert!(!first.contains("oxlint"));
    run(root, &["add", "oxlint"], true);
    let second = fs::read_to_string(&path).unwrap();
    assert!(second.contains(r#""exports":{"node":"./a.js","default":"./b.js"}"#));
    let pkg: serde_json::Value = serde_json::from_str(&second).unwrap();
    assert_eq!(pkg["scripts"]["lint"], "mine");
    assert!(pkg["scripts"]["fmt:all"].is_string());
    assert!(pkg["scripts"]["lint:all"].is_string());
    run(root, &["add", "oxlint", "oxfmt"], true);
    assert_eq!(fs::read_to_string(&path).unwrap(), second);
    assert_eq!(fs::read_dir(root).unwrap().count(), 4);
    for file in [".gitignore", ".prettierignore", ".eslintignore"] {
        assert_eq!(
            fs::read_to_string(root.join(file)).unwrap(),
            "src/vendor/\n"
        );
    }
}

#[test]
fn quality_conflicts_prevent_partial_build_setup() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let path = root.join("package.json");
    for manifest in [
        r#"{"scripts":{"lint:all":"mine"}}"#,
        r#"{"scripts":false}"#,
        r#"{"tangi":{"outDir":"out' && echo unsafe #"}}"#,
    ] {
        fs::write(&path, manifest).unwrap();
        run(root, &["add", "bun", "oxfmt", "oxlint"], false);
        assert_eq!(fs::read_to_string(&path).unwrap(), manifest);
        assert!(!root.join("tangi").exists());
    }
    for manifest in ["{}", r#"{"name":"example"}"#] {
        fs::write(&path, manifest).unwrap();
        run(root, &["add", "oxlint"], true);
        let pkg: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert!(pkg["scripts"]["lint:all"].is_string());
    }
}

#[test]
fn combined_tools_preflight_all_configs_and_share_plugins() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let manifest = r#"{"scripts":{"build":"keep"}}"#;
    fs::write(root.join("package.json"), manifest).unwrap();
    let vite = "import {defineConfig as config} from 'vite'\r\nexport default config({/*keep*/base:'/app/'})\r\n";
    fs::write(root.join("vite.config.mts"), vite).unwrap();
    let bunup = root.join("bunup.config.ts");
    fs::write(&bunup, "export default makeConfig()").unwrap();
    let args = [
        "add",
        "bun",
        "bun-build",
        "vite",
        "tsdown",
        "bunup",
        "esbuild",
        "bun",
    ];
    run(root, &args, false);
    assert!(!root.join("tangi").exists());
    assert_eq!(
        fs::read_to_string(root.join("vite.config.mts")).unwrap(),
        vite
    );
    fs::remove_file(bunup).unwrap();
    let mut preview = args.to_vec();
    preview.push("--dry-run");
    run(root, &preview, true);
    assert!(!root.join("tangi").exists());
    run(root, &args, true);
    let second = run(root, &args, true);
    assert!(String::from_utf8_lossy(&second.stdout).contains("already configured"));
    assert_eq!(
        fs::read_to_string(root.join("package.json")).unwrap(),
        manifest
    );
    let result = fs::read_to_string(root.join("vite.config.mts")).unwrap();
    assert!(result.contains("plugins: [tangi()], /*keep*/base:'/app/'"));
    assert!(!root.join("vite.config.ts").exists());
    fs::write(root.join("tangi/bun.ts"), "mine").unwrap();
    run(root, &["add", "bunup"], false);
    assert_eq!(
        fs::read_to_string(root.join("tangi/bun.ts")).unwrap(),
        "mine"
    );
}

#[cfg(unix)]
#[test]
fn tool_setup_refuses_links_including_dangling_outputs() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("package.json"), "{}").unwrap();
    fs::create_dir(root.join("tangi")).unwrap();
    std::os::unix::fs::symlink("../victim", root.join("tangi/preload.ts")).unwrap();
    run(root, &["add", "bun"], false);
    assert!(!root.join("victim").exists());
    assert!(!root.join("tangi/core.ts").exists());
}

#[test]
fn package_imports_respect_custom_output_and_preserve_unrelated_conditions() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let manifest = root.join("package.json");
    let original = r##"{"type":"module","imports":{"#ui/*":{"node":"./server/*","default":"./client/*"}},"tangi":{"outDir":"./generated/js"}}"##;
    fs::write(&manifest, original).unwrap();
    run(root, &["add", "imports", "--dry-run"], true);
    assert_eq!(fs::read_to_string(&manifest).unwrap(), original);
    run(root, &["add", "imports"], true);
    assert!(!root.join("tangi").exists());
    let first = fs::read_to_string(&manifest).unwrap();
    run(root, &["add", "imports"], true);
    assert_eq!(fs::read_to_string(&manifest).unwrap(), first);
    fs::create_dir_all(root.join("src/nested")).unwrap();
    fs::write(
        root.join("src/nested/ice.tg"),
        "export fn cold(n: number): boolean { n < 0 }",
    )
    .unwrap();
    run(root, &["build"], true);
    fs::write(root.join("main.mjs"), "import { cold } from '#tangi/nested/ice'; console.log(cold(-1), import.meta.resolve('#ui/card'));").unwrap();
    let output = Command::new("node")
        .current_dir(root)
        .arg("main.mjs")
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let result = String::from_utf8(output.stdout).unwrap();
    assert!(
        result.starts_with("true ") && result.trim().ends_with("/server/card"),
        "{result}"
    );
}

#[test]
fn conflicting_imports_abort_the_entire_plan() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let manifest = root.join("package.json");
    for conflict in [
        r##"{"type":"module","imports":{"#tangi/*":"./other/*"}}"##,
        r##"{"type":"module","imports":{"#tangi/ice":"./mine.js"}}"##,
        r##"{"type":"module","imports":{"#*":"./mine/*"}}"##,
        r#"{"type":"module","tangi":{"emit":"ts"}}"#,
        r#"{"type":"module","tangi":"./src/index.tg"}"#,
        "{}",
        r#"{"type":"commonjs"}"#,
    ] {
        fs::write(&manifest, conflict).unwrap();
        run(root, &["add", "bun", "imports"], false);
        assert_eq!(fs::read_to_string(&manifest).unwrap(), conflict);
        assert!(!root.join("tangi").exists());
    }
}

#[test]
fn imports_preflight_checks_the_proposed_output() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let manifest = root.join("package.json");
    let original = r#"{"type":"module"}"#;
    fs::write(&manifest, original).unwrap();
    fs::create_dir(root.join("dist")).unwrap();
    fs::write(root.join("dist/package.json"), "{}").unwrap();
    run(root, &["add", "imports"], false);
    assert_eq!(fs::read_to_string(&manifest).unwrap(), original);
    #[cfg(unix)]
    {
        fs::rename(root.join("dist"), root.join("moved")).unwrap();
        std::os::unix::fs::symlink("moved", root.join("dist")).unwrap();
        run(root, &["add", "imports", "--dry-run"], false);
    }
}

#[test]
fn package_init_preserves_edits_and_rejects_unrelated_directories() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    run(root, &["init", "My App", "--dry-run"], true);
    assert!(!root.join("My App").exists());
    run(root, &["init", "My App"], true);
    let app = root.join("My App");
    assert!(app.join("main.mjs").is_file());
    let manifest = app.join("package.json");
    let mut pkg: serde_json::Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    assert_eq!(pkg["name"], "@local/my-app");
    assert!(pkg["devDependencies"]["@types/node"].is_string());
    assert!(
        fs::read_to_string(app.join("tangi.jsonc"))
            .unwrap()
            .contains(r#""runtime": "node""#)
    );
    // Reinitializing older starters must not opt them into runtime checking.
    fs::remove_file(app.join("tangi.jsonc")).unwrap();
    pkg["scripts"]["dev"] = "custom".into();
    let edited = pkg.to_string();
    fs::write(&manifest, &edited).unwrap();
    fs::write(app.join("src/index.tg"), "mine").unwrap();
    run(&app, &["init"], true);
    run(&app, &["init", "--template", "library"], false);
    assert_eq!(fs::read_to_string(manifest).unwrap(), edited);
    assert_eq!(
        fs::read_to_string(app.join("src/index.tg")).unwrap(),
        "mine"
    );
    assert!(!app.join("tangi.jsonc").exists());
    run(root, &["init"], false);
    assert!(!root.join("package.json").exists());
    run(root, &["add", "library"], false);
}

#[test]
fn workspace_membership_uses_the_nearest_root_and_never_installs() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let member = |path: &str, ok| {
        run(
            root,
            &["init", path, "--template", "library", "--workspace"],
            ok,
        )
    };
    member("packages/domain", false);
    let manifest = r#"{"workspaces":{"packages":["./packages/*", "!packages/skip", "inner/**"]}}"#;
    fs::write(root.join("package.json"), manifest).unwrap();
    fs::create_dir(root.join("inner")).unwrap();
    fs::write(
        root.join("inner/package.json"),
        r#"{"workspaces":["apps/*"]}"#,
    )
    .unwrap();
    for path in [
        "inner/packages/domain",
        "packages/skip",
        "packages/a/b",
        "outside/domain",
        "packages/../other",
    ] {
        member(path, false);
        assert!(!root.join(path).exists());
    }
    run(
        root,
        &[
            "init",
            "packages/domain",
            "--template",
            "library",
            "--workspace",
            "--dry-run",
        ],
        true,
    );
    assert!(!root.join("packages").exists());
    member("packages/domain", true);
    member("inner/apps/demo", true);
    assert_eq!(
        fs::read_to_string(root.join("package.json")).unwrap(),
        manifest
    );
    assert!(!root.join("bun.lock").exists());
    assert!(root.join("packages/domain/integration.md").is_file());
    let domain: serde_json::Value =
        serde_json::from_slice(&fs::read(root.join("packages/domain/package.json")).unwrap())
            .unwrap();
    assert_eq!(domain["name"], "@local/domain");
    assert_eq!(domain["private"], true);
    assert!(domain["devDependencies"]["@types/node"].is_null());
    assert!(
        fs::read_to_string(root.join("packages/domain/tangi.jsonc"))
            .unwrap()
            .contains(r#""runtime": "es""#)
    );
    run(
        root,
        &["init", "packages/legacy", "--template", "workspace"],
        false,
    );
    for template in ["standalone", "library", "react", "tanstack"] {
        run(
            root,
            &[
                "init",
                "outside/web",
                "--template",
                template,
                "--workspace",
                "--dry-run",
            ],
            false,
        );
        run(
            root,
            &[
                "init",
                "packages/web",
                "--template",
                template,
                "--workspace",
                "--dry-run",
            ],
            true,
        );
    }
    assert!(!root.join("packages/web").exists());
    run(root, &["init", "packages/cli", "--workspace"], true);
    assert!(root.join("packages/cli/main.mjs").is_file());
    assert!(
        fs::read_to_string(root.join("packages/cli/tangi.jsonc"))
            .unwrap()
            .contains(r#""runtime": "node""#)
    );
}

#[test]
fn init_is_non_destructive_and_dry_run_needs_no_bun() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let help = run(root, &["init", "--help"], true);
    assert!(String::from_utf8_lossy(&help.stdout).contains("tanstack"));
    run(root, &["init", "--template", "unknown"], false);
    for template in ["react", "tanstack"] {
        run(
            root,
            &["init", "two words", "--template", template, "--dry-run"],
            true,
        );
    }
    let failed = run(root, &["init", "two words", "--template", "react"], false);
    assert!(String::from_utf8_lossy(&failed.stderr).contains("Bun"));
    assert!(!root.join("two words").exists());
    fs::create_dir(root.join("src")).unwrap();
    fs::write(root.join("src/main.tg"), "mine").unwrap();
    let failed = run(root, &["init", "--template", "react"], false);
    assert!(String::from_utf8_lossy(&failed.stderr).contains("not an empty directory"));
    assert_eq!(
        fs::read_to_string(root.join("src/main.tg")).unwrap(),
        "mine"
    );
}

#[cfg(unix)]
#[test]
fn failed_generator_never_publishes_partial_files() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let bun = root.join("bun");
    fs::write(&bun, "#!/bin/sh\necho partial > partial\nexit 42\n").unwrap();
    fs::set_permissions(&bun, fs::Permissions::from_mode(0o755)).unwrap();
    let result = run(
        root,
        &["init", "two words", "--template", "tanstack"],
        false,
    );
    assert!(String::from_utf8_lossy(&result.stderr).contains("42"));
    assert_eq!(fs::read_dir(root).unwrap().count(), 1);
}

const PACKAGE: &str = r#"{"scripts":{"dev":"vite --host","build":"vite build"},"dependencies":{"react":"^19.2.0","react-dom":"19.2.0","typescript":"6","vite":"8","@types/react":"19","@types/react-dom":"19","@types/node":"22"},"exports":{"node":"./node.js","default":"./index.js"}}"#;
const VITE: &str = "import react from '@vitejs/plugin-react'\nimport {defineConfig} from 'vite'\nexport default defineConfig({ plugins:[react()] })";

#[test]
fn plan_checks_conflicts_before_writing_and_reruns_are_clean() {
    for template in ["react", "tanstack"] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::create_dir_all(root.join("src/routes")).unwrap();
        let (entry, body, config) = if template == "react" {
            (
                "src/App.tsx",
                "export default function App(){return <h1>Mine</h1>}",
                VITE.to_owned(),
            )
        } else {
            (
                "src/routes/index.tsx",
                "export const Route = createFileRoute('/')({component:Home}); function Home(){return (<main>Mine</main>)}",
                format!(
                    "import {{tanstackStart}} from '@tanstack/react-start/plugin/vite'\n{}",
                    VITE.replace("[react()]", "[tanstackStart(),react()]")
                ),
            )
        };
        let write = |path: &str, text: &str| fs::write(root.join(path), text).unwrap();
        let read = |path: &str| fs::read_to_string(root.join(path)).unwrap();
        write("package.json", PACKAGE);
        write("vite.config.ts", &config);
        write("src/main.tg", "keep me");
        write("tsconfig.json", r#"{"compilerOptions":{"strict":false}}"#);
        write(entry, body);
        run(root, &["add", template], false);
        write("tsconfig.json", "{}");
        write("src/review.tg", "user data");
        run(root, &["add", template], false);
        assert_eq!(read("src/review.tg"), "user data");
        fs::remove_file(root.join("src/review.tg")).unwrap();
        fs::create_dir(root.join("src/TangiReview")).unwrap();
        write("src/TangiReview/index.tsx", "export const existing = 1");
        run(root, &["add", template], false);
        assert_eq!(
            read("src/TangiReview/index.tsx"),
            "export const existing = 1"
        );
        assert!(!root.join("src/TangiReview.tsx").exists());
        fs::remove_dir_all(root.join("src/TangiReview")).unwrap();
        for sibling in ["src/TangiReview.ts", "src/TangiReview.js"] {
            write(sibling, "export const existing = 1");
            run(root, &["add", template], false);
            assert_eq!(read(sibling), "export const existing = 1");
            fs::remove_file(root.join(sibling)).unwrap();
        }
        run(root, &["add", template, "--dry-run"], true);
        assert_eq!(read("package.json"), PACKAGE);
        assert!(!root.join("src/review.tg").exists());
        assert!(!root.join("src/TangiReview.tsx").exists());
        assert_eq!(read("vite.config.ts"), config);
        assert_eq!(read(entry), body);
        assert!(!root.join("tangi").exists());
        run(root, &["add", template, "imports"], false);
        assert!(!root.join("src/TangiReview.tsx").exists());
        let args = ["add", template, "oxfmt", "oxlint"];
        run(root, &args, true);
        let second = run(root, &args, true);
        assert!(read("package.json").contains("fmt:all"));
        assert!(String::from_utf8_lossy(&second.stdout).contains("already configured"));
        assert!(!root.join("tangi.jsonc").exists());
        // Existing runtime choices are user-owned, even when adding again.
        write(
            "tangi.jsonc",
            "{ // keep my runtime\n \"runtime\": \"bun\",\n}\n",
        );
        run(root, &args, true);
        assert_eq!(
            read("tangi.jsonc"),
            "{ // keep my runtime\n \"runtime\": \"bun\",\n}\n"
        );
        assert_eq!(read("src/main.tg"), "keep me");
        assert!(read(entry).contains("Mine"));
        assert_eq!(read(entry).matches("<TangiReview ").count(), 1);
        assert!(read("package.json").contains("tangi build src && vite --host"));
        assert!(
            read("package.json")
                .contains(r#""exports":{"node":"./node.js","default":"./index.js"}"#)
        );
        assert_eq!(read("vite.config.ts").matches("tangi()").count(), 1);
    }
}

#[test]
fn framework_custom_output_preserves_user_configuration() {
    for template in ["react", "tanstack"] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::create_dir_all(root.join("src/routes")).unwrap();
        let mut package: serde_json::Value = serde_json::from_str(PACKAGE).unwrap();
        package["tangi"] = serde_json::json!({"emit":"ts","outDir":"generated/types"});
        fs::write(root.join("package.json"), package.to_string()).unwrap();
        let config = if template == "react" {
            VITE.to_owned()
        } else {
            format!(
                "import {{tanstackStart}} from '@tanstack/react-start/plugin/vite'\n{}",
                VITE.replace("[react()]", "[tanstackStart(),react()]")
            )
        };
        fs::write(root.join("vite.config.ts"), config).unwrap();
        let entry = if template == "react" {
            "src/App.tsx"
        } else {
            "src/routes/index.tsx"
        };
        fs::write(root.join(entry), if template == "react" {
            "export default function App(){return <h1>Mine</h1>}"
        } else {
            "export const Route = createFileRoute('/')({component:Home}); function Home(){return (<main>Mine</main>)}"
        }).unwrap();
        let tsconfig = "{/* user config */\"compilerOptions\":{\"rootDirs\":[\"src\",\"custom\"]},\"include\":[\"src\"]}";
        fs::write(root.join("tsconfig.json"), tsconfig).unwrap();
        let runtime = "{ // keep runtime\n \"runtime\": \"bun\"\n}";
        fs::write(root.join("tangi.jsonc"), runtime).unwrap();
        fs::create_dir(root.join("nested")).unwrap();
        fs::write(root.join("nested/package.json"), "{}").unwrap();
        let mut rejected = vec!["../generated", "/tmp/generated", ".", "nested/output"];
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(root.join("nested"), root.join("linked")).unwrap();
            rejected.push("linked/output");
        }
        for output in rejected {
            package["tangi"]["outDir"] = serde_json::json!(output);
            fs::write(root.join("package.json"), package.to_string()).unwrap();
            let files = [
                "package.json",
                "vite.config.ts",
                "tsconfig.json",
                "tangi.jsonc",
                entry,
            ];
            let before: Vec<_> = files
                .iter()
                .map(|file| fs::read(root.join(file)).unwrap())
                .collect();
            for args in [vec!["add", template, "--dry-run"], vec!["add", template]] {
                run(root, &args, false);
                for (file, contents) in files.iter().zip(&before) {
                    assert_eq!(
                        &fs::read(root.join(file)).unwrap(),
                        contents,
                        "{template}: {output}: {file}"
                    );
                }
                for file in [
                    "src/review.tg",
                    "src/TangiReview.tsx",
                    "tangi",
                    ".gitignore",
                ] {
                    assert!(!root.join(file).exists(), "{template}: {output}: {file}");
                }
            }
        }
        package["tangi"]["outDir"] = serde_json::json!("generated/types");
        fs::write(root.join("package.json"), package.to_string()).unwrap();
        run(root, &["add", template], true);
        let after = fs::read_to_string(root.join("tsconfig.json")).unwrap();
        assert!(after.contains("/* user config */"));
        assert!(after.contains("\"custom\""));
        assert!(after.contains("\"./generated/types/src\""));
        assert!(!after.contains(".tangi/src"));
        assert_eq!(
            fs::read_to_string(root.join("tangi.jsonc")).unwrap(),
            runtime
        );
        run(root, &["add", template], true);
        assert_eq!(
            fs::read_to_string(root.join("tsconfig.json")).unwrap(),
            after
        );
    }
}
