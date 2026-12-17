//! Integration tests for npm `exports` resolution (issue #1433).
//!
//! Each test installs a synthetic package into a temporary `node_modules`
//! tree, resolves its declaration file the way the compiler does, and runs the
//! checker over Floe code that imports from it. No network and no npm.

use std::collections::HashMap;
use std::path::Path;

use floe_core::checker::{Checker, ErrorCode};
use floe_core::interop::{DtsExport, find_package_dts, parse_dts_exports};
use floe_core::parser::Parser;

/// Write a package into a synthetic `node_modules` tree under `root`.
fn install(root: &Path, name: &str, manifest: &str, files: &[(&str, &str)]) {
    let pkg_dir = root.join("node_modules").join(name);
    std::fs::create_dir_all(&pkg_dir).expect("create package directory");
    std::fs::write(pkg_dir.join("package.json"), manifest).expect("write manifest");
    for (relative, content) in files {
        let path = pkg_dir.join(relative);
        std::fs::create_dir_all(path.parent().expect("file has a parent")).expect("create dir");
        std::fs::write(path, content).expect("write file");
    }
}

/// Resolve one specifier the way the compiler does and parse its exports.
fn dts_exports(root: &Path, specifier: &str) -> Option<Vec<DtsExport>> {
    let path = find_package_dts(root, specifier)?;

    parse_dts_exports(&path).ok()
}

/// Check Floe source against the declaration files of the named specifiers.
/// Returns the diagnostics and the inferred type of every top-level binding.
fn check_with_packages(
    root: &Path,
    specifiers: &[&str],
    source: &str,
) -> (
    Vec<floe_core::diagnostic::Diagnostic>,
    HashMap<String, String>,
) {
    let mut dts_imports = HashMap::new();
    for specifier in specifiers {
        let exports = dts_exports(root, specifier)
            .unwrap_or_else(|| panic!("specifier `{specifier}` should resolve"));
        dts_imports.insert((*specifier).to_string(), exports);
    }
    let program = Parser::new(source)
        .parse_program()
        .expect("fixture should parse");
    let checker = Checker::with_all_imports(HashMap::new(), dts_imports);
    let (diags, types, _, _) = checker.check_with_types(&program);

    (diags, types)
}

fn has_code(diags: &[floe_core::diagnostic::Diagnostic], code: ErrorCode) -> bool {
    diags
        .iter()
        .any(|diag| diag.code.as_deref() == Some(code.code()))
}

/// A `package.json` shaped like `date-fns-tz@3.2.0`: `exports` points at `.js`
/// files and declares no `types` condition.
const EXPORTS_WITHOUT_TYPES: &str = r#"{
    "name": "zoned",
    "exports": {
        "./package.json": "./package.json",
        ".": { "import": "./dist/esm/index.js", "require": "./dist/cjs/index.js" },
        "./toZonedTime": {
            "import": "./dist/esm/toZonedTime/index.js",
            "require": "./dist/cjs/toZonedTime/index.js"
        }
    }
}"#;

/// The declaration that both the root entry and the subpath entry ship.
const TO_ZONED_TIME: &str =
    "export declare function toZonedTime(date: string, tz: string): string;\n";

#[test]
fn exports_without_a_types_condition_type_checks_its_calls() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path();
    install(
        root,
        "zoned",
        EXPORTS_WITHOUT_TYPES,
        &[
            ("dist/esm/index.js", "export function toZonedTime() {}"),
            ("dist/esm/index.d.ts", TO_ZONED_TIME),
        ],
    );

    let (diags, types) = check_with_packages(
        root,
        &["zoned"],
        r#"
import trusted { toZonedTime } from "zoned"
let _shifted = toZonedTime("2024-01-01", "Asia/Tokyo")
"#,
    );

    assert!(
        !has_code(&diags, ErrorCode::UncheckedForeignArguments),
        "call should be type-checked, got: {:?}",
        diags.iter().map(|d| &d.message).collect::<Vec<_>>()
    );
    assert_eq!(types.get("_shifted").map(String::as_str), Some("string"));
}

#[test]
fn a_subpath_import_type_checks_its_calls() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path();
    install(
        root,
        "zoned",
        EXPORTS_WITHOUT_TYPES,
        &[
            ("dist/esm/index.d.ts", TO_ZONED_TIME),
            ("dist/esm/toZonedTime/index.d.ts", TO_ZONED_TIME),
        ],
    );

    let (diags, types) = check_with_packages(
        root,
        &["zoned/toZonedTime"],
        r#"
import trusted { toZonedTime } from "zoned/toZonedTime"
let _shifted = toZonedTime("2024-01-01", "Asia/Tokyo")
"#,
    );

    assert!(
        !has_code(&diags, ErrorCode::UncheckedForeignArguments),
        "subpath call should be type-checked, got: {:?}",
        diags.iter().map(|d| &d.message).collect::<Vec<_>>()
    );
    assert_eq!(types.get("_shifted").map(String::as_str), Some("string"));
}

/// Node and TypeScript reject directory-only export targets.
#[test]
fn a_target_that_names_a_directory_stays_unresolved() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path();
    install(
        root,
        "dirpkg",
        r#"{ "name": "dirpkg", "exports": { ".": { "import": "./lib" } } }"#,
        &[(
            "lib/index.d.ts",
            "export declare function shout(text: string): string;\n",
        )],
    );

    assert!(find_package_dts(root, "dirpkg").is_none());
    #[cfg(feature = "native")]
    for expr in ["shout", "shout(\"hey\")"] {
        let source = format!("import trusted {{ shout }} from \"dirpkg\"\nlet _loud = {expr}");
        let diagnostics = floe_core::build::PackageCompiler::new(root.into())
            .check_file(&root.join("main.fl"), &source);
        assert!(
            diagnostics
                .iter()
                .any(|d| d.code.as_deref() == Some("TS2307")),
            "{diagnostics:?}"
        );
        assert!(
            !diagnostics
                .iter()
                .any(|d| d.code.as_deref() == Some("E013")),
            "{diagnostics:?}"
        );
    }
}

#[test]
fn exports_hide_unlisted_and_null_subpaths_even_when_declarations_exist() {
    let dir = tempfile::tempdir().expect("tempdir");
    install(
        dir.path(),
        "sealed",
        r#"{
        "exports": { "./public": { "types": "./public.d.ts" }, "./private": null }
    }"#,
        &[
            ("public.d.ts", "export declare const value: string;"),
            ("private.d.ts", "export declare const secret: string;"),
            ("unlisted.d.ts", "export declare const secret: string;"),
        ],
    );
    assert!(find_package_dts(dir.path(), "sealed/public").is_some());
    assert!(find_package_dts(dir.path(), "sealed/private").is_none());
    assert!(find_package_dts(dir.path(), "sealed/unlisted").is_none());
}

/// Regression for `date-fns@4.1.0`, which declares `types` conditions inside
/// nested `import` and `require` entries.
///
/// The `types` target names a file that the extension swap of its `default`
/// sibling cannot reach, and a decoy sits where that swap lands. The test
/// therefore fails if the resolver ignores the `types` condition.
#[test]
fn explicit_types_conditions_still_type_check_their_calls() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path();
    install(
        root,
        "dates",
        r#"{
            "name": "dates",
            "exports": {
                ".": {
                    "require": { "types": "./types/index.d.cts", "default": "./index.cjs" },
                    "import": { "types": "./types/index.d.ts", "default": "./index.js" }
                }
            }
        }"#,
        &[
            (
                "types/index.d.ts",
                "export declare function addDays(date: string, amount: number): string;\n",
            ),
            (
                "types/index.d.cts",
                "export declare function addDays(): void;\n",
            ),
            // The decoy that the extension swap of `./index.js` reaches.
            ("index.d.ts", "export declare function addDays(): void;\n"),
        ],
    );

    let (diags, types) = check_with_packages(
        root,
        &["dates"],
        r#"
import trusted { addDays } from "dates"
let _later = addDays("2024-01-01", 1)
"#,
    );

    assert!(
        !has_code(&diags, ErrorCode::UncheckedForeignArguments),
        "call should be type-checked, got: {:?}",
        diags.iter().map(|d| &d.message).collect::<Vec<_>>()
    );
    assert_eq!(types.get("_later").map(String::as_str), Some("string"));
}

/// The fallback must not invent a declaration file. A package that ships only
/// JavaScript stays unresolved, so the caller can report E013.
#[test]
fn a_package_without_any_declaration_file_stays_unresolved() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path();
    install(
        root,
        "jsonly",
        r#"{ "name": "jsonly", "exports": { ".": { "import": "./dist/index.js" } } }"#,
        &[("dist/index.js", "export const value = 1;\n")],
    );

    assert!(find_package_dts(root, "jsonly").is_none());
}

#[test]
#[cfg(feature = "native")]
fn parsed_options_select_custom_conditions_without_changing_default_lookups() {
    let dir = tempfile::tempdir().expect("tempdir");
    install(
        dir.path(),
        "conditional",
        r#"{
        "exports": {
            "development": { "types": "./development.d.ts" },
            "types": "./production.d.ts"
        }
    }"#,
        &[
            ("development.d.ts", "export declare const debug: true;"),
            ("production.d.ts", "export declare const debug: false;"),
        ],
    );
    let child = dir.path().join("app");
    std::fs::create_dir(&child).unwrap();
    std::fs::write(
        dir.path().join("base.json"),
        r#"{"compilerOptions":{"moduleResolution":"bundler","customConditions":["development"]}}"#,
    )
    .unwrap();
    std::fs::write(child.join("tsconfig.json"), r#"{"extends":"../base.json"}"#).unwrap();
    assert_eq!(
        find_package_dts(&child, "conditional"),
        Some(dir.path().join("node_modules/conditional/development.d.ts"))
    );
    assert_eq!(
        find_package_dts(dir.path(), "conditional"),
        Some(dir.path().join("node_modules/conditional/production.d.ts"))
    );
}
