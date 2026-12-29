//! Owned names and member types for the current Tangi module. TSRS owns
//! library selection, reference directives, declaration merging and globals.

use std::collections::{HashMap, HashSet};
#[cfg(all(test, feature = "native"))]
use std::path::{Path, PathBuf};

use crate::checker::Type;

/// Ambient declarations parsed from TypeScript lib files.
#[derive(Debug, Default, Clone)]
pub struct AmbientDeclarations {
    /// Global variables/functions (e.g., `window`, `document`, `navigator`, `fetch`).
    pub globals: Vec<(String, Type)>,
    /// Type definitions (interfaces) for resolving member access.
    ///
    /// A namespace member is here twice: under its bare name, and under its
    /// qualified name (`DateTimeFormat` and `Intl.DateTimeFormat`). The
    /// qualified key is what a dotted type annotation writes, so the type
    /// resolver reads it to tell `Intl.DateTimeFormat` from `Intl.Nope`.
    pub types: HashMap<String, Type>,
    /// Names of ambient namespaces (`declare namespace Intl { ... }`), including
    /// the qualified name of a nested one (`NodeJS`, `Intl`, `JSX`, `A.B`).
    ///
    /// The type resolver reads this set to decide whether a dotted name that
    /// `types` does not carry names a real namespace, and so reports a bad
    /// member, or names nothing at all.
    pub namespaces: HashSet<String>,
}

#[cfg(all(test, feature = "native"))]
fn load_ambient_types(dir: &Path) -> Option<AmbientDeclarations> {
    let mut project = super::native::Project::open(dir).unwrap();
    Some(project.globals(None, false).unwrap())
}

#[cfg(all(test, feature = "native"))]
mod tests {
    use super::*;

    fn parse_ambient_lib(content: &str) -> AmbientDeclarations {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let package = root.join("node_modules/@types/fixture");
        std::fs::create_dir_all(&package).unwrap();
        std::fs::write(package.join("index.d.ts"), content).unwrap();
        std::fs::write(
            root.join("tsconfig.json"),
            r#"{"compilerOptions":{"lib":[],"types":["fixture"]}}"#,
        )
        .unwrap();
        load_ambient_types(root).unwrap()
    }

    #[test]
    fn parse_declare_var() {
        let content = r#"
            interface Window {
                location: Location;
                innerWidth: number;
            }
            interface Location {
                href: string;
                origin: string;
            }
            declare var window: Window;
            interface Document { title: string; }
            declare var document: Document;
        "#;

        let result = parse_ambient_lib(content);

        assert_eq!(result.globals.len(), 2);
        assert_eq!(result.globals[0].0, "window");
        assert_eq!(result.globals[1].0, "document");

        assert!(
            matches!(&result.globals[0].1, Type::Foreign { name, .. } if name == "Window"),
            "expected Foreign(\"Window\"), got {:?}",
            result.globals[0].1
        );

        assert!(result.types.contains_key("Window"));
        assert!(result.types.contains_key("Location"));

        if let Type::Record(fields) = &result.types["Window"] {
            assert!(fields.iter().any(|(name, _)| name == "location"));
            assert!(fields.iter().any(|(name, _)| name == "innerWidth"));
        } else {
            panic!(
                "Window should be a Record, got {:?}",
                result.types["Window"]
            );
        }
    }

    #[test]
    fn parse_declare_function() {
        let content = r#"
            declare function setTimeout(handler: () => void, timeout: number): number;
            declare function clearTimeout(id: number): void;
        "#;

        let result = parse_ambient_lib(content);

        assert_eq!(result.globals.len(), 2);
        assert_eq!(result.globals[0].0, "setTimeout");
        assert_eq!(result.globals[1].0, "clearTimeout");

        assert!(
            matches!(&result.globals[0].1, Type::Function { .. }),
            "expected Function, got {:?}",
            result.globals[0].1
        );
    }

    #[test]
    fn parse_interface_extends() {
        let content = r#"
            interface NavigatorID {
                userAgent: string;
            }
            interface NavigatorLanguage {
                language: string;
            }
            interface Navigator extends NavigatorID, NavigatorLanguage {
                clipboard: Clipboard;
            }
            interface Clipboard {
                writeText(text: string): Promise<void>;
            }
            declare var navigator: Navigator;
        "#;

        let result = parse_ambient_lib(content);

        if let Type::Record(fields) = &result.types["Navigator"] {
            let field_names: Vec<&str> = fields.iter().map(|(n, _)| n.as_str()).collect();
            assert!(field_names.contains(&"userAgent"), "missing userAgent");
            assert!(field_names.contains(&"language"), "missing language");
            assert!(field_names.contains(&"clipboard"), "missing clipboard");
        } else {
            panic!(
                "Navigator should be a Record, got {:?}",
                result.types["Navigator"]
            );
        }
    }

    #[test]
    fn window_keeps_its_interface_in_the_global_intersection() {
        let content = r#"
            interface Window {
                location: Location;
            }
            declare var window: Window & typeof globalThis;
        "#;

        let result = parse_ambient_lib(content);

        assert!(
            matches!(&result.globals[0].1, Type::Foreign { name, .. } if name == "Window"),
            "expected Foreign(\"Window\"), got {:?}",
            result.globals[0].1
        );
    }

    #[test]
    fn declare_global_extracts_globals() {
        let content = r#"
            export {};
            declare global {
                function fetch(input: string): Promise<Response>;
                var process: NodeJS.Process;
                interface Response {
                    ok: boolean;
                }
            }
        "#;

        let result = parse_ambient_lib(content);

        let global_names: Vec<&str> = result.globals.iter().map(|(n, _)| n.as_str()).collect();
        assert!(
            global_names.contains(&"fetch"),
            "missing fetch from declare global"
        );
        assert!(
            global_names.contains(&"process"),
            "missing process from declare global"
        );

        assert!(
            result.types.contains_key("Response"),
            "missing Response interface from declare global"
        );
    }

    #[test]
    fn top_level_type_alias_registers_as_ambient_type() {
        let content = r#"
            type AlgorithmIdentifier = string | { name: string };
        "#;
        let result = parse_ambient_lib(content);
        assert!(
            result.types.contains_key("AlgorithmIdentifier"),
            "expected AlgorithmIdentifier in types, got {:?}",
            result.types.keys().collect::<Vec<_>>()
        );
    }

    #[test]
    fn type_alias_inside_declare_global_registers() {
        let content = r#"
            export {};
            declare global {
                type MyToken = string;
            }
        "#;
        let result = parse_ambient_lib(content);
        assert!(result.types.contains_key("MyToken"));
    }

    #[test]
    fn namespace_names_are_recorded() {
        // The type collectors flatten a namespace member to its bare name, so
        // the namespace set is the only record that the namespace exists.
        let content = r#"
            export {};
            declare global {
            declare namespace Intl {
                interface DateTimeFormat { format(d: Date): string; }
                type LocalesArgument = string;
            }
                namespace NodeJS {
                    interface Timeout { ref(): Timeout; }
                }
            }
        "#;
        let result = parse_ambient_lib(content);

        assert!(
            result.namespaces.contains("Intl"),
            "{:?}",
            result.namespaces
        );
        assert!(
            result.namespaces.contains("NodeJS"),
            "a namespace inside `declare global` counts too: {:?}",
            result.namespaces
        );
        // The members stay under their bare names, which is what this fixes.
        assert!(result.types.contains_key("DateTimeFormat"));
        assert!(result.types.contains_key("Timeout"));
    }

    #[test]
    fn nested_namespace_records_its_qualified_name() {
        let content = r#"
            declare namespace A {
                namespace B {
                    interface C { x: number; }
                }
            }
        "#;
        let result = parse_ambient_lib(content);

        assert!(result.namespaces.contains("A"), "{:?}", result.namespaces);
        assert!(result.namespaces.contains("A.B"), "{:?}", result.namespaces);
    }

    #[test]
    fn namespace_members_are_recorded_under_their_qualified_names() {
        // #1543. The bare key stays, because every existing lookup uses it.
        // The qualified key is the one a dotted type annotation writes.
        let content = r#"
            declare namespace Intl {
                interface DateTimeFormat { format(d: string): string; }
                type Locale = string;
                class Segmenter { segment(s: string): string; }
                enum Weekday { Mon, Tue }
            }
        "#;
        let result = parse_ambient_lib(content);

        for name in [
            "Intl.DateTimeFormat",
            "Intl.Locale",
            "Intl.Segmenter",
            "Intl.Weekday",
        ] {
            assert!(
                result.types.contains_key(name),
                "expected {name}, got {:?}",
                result.types.keys().collect::<Vec<_>>()
            );
        }
        assert!(
            result.types.contains_key("DateTimeFormat"),
            "the bare key must stay, got {:?}",
            result.types.keys().collect::<Vec<_>>()
        );
    }

    #[test]
    fn a_namespace_member_that_names_a_value_is_not_recorded_as_a_type() {
        // `var` and `function` name values. A dotted type that points at one
        // is a mistake, so the qualified key must not carry it.
        let content = r#"
            declare namespace Intl {
                var DateTimeFormat: number;
                function of(x: string): string;
            }
        "#;
        let result = parse_ambient_lib(content);

        assert!(
            !result.types.contains_key("Intl.DateTimeFormat"),
            "a var is not a type, got {:?}",
            result.types.keys().collect::<Vec<_>>()
        );
        assert!(
            !result.types.contains_key("Intl.of"),
            "a function is not a type, got {:?}",
            result.types.keys().collect::<Vec<_>>()
        );
    }

    #[test]
    fn a_nested_namespace_member_carries_the_full_prefix() {
        let content = r#"
            declare namespace React {
                namespace JSX {
                    interface Element { type: string; }
                }
            }
        "#;
        let result = parse_ambient_lib(content);

        assert!(
            result.types.contains_key("React.JSX.Element"),
            "expected React.JSX.Element, got {:?}",
            result.types.keys().collect::<Vec<_>>()
        );
    }

    #[test]
    fn declare_module_is_not_a_namespace() {
        // `declare module "pkg"` names a module, not a namespace, and a Tangi
        // type never writes `"pkg".Thing`.
        let content = r#"
            declare module "some-pkg" {
                export interface Thing { x: number; }
            }
        "#;
        let result = parse_ambient_lib(content);

        assert!(
            result.namespaces.is_empty(),
            "expected no namespaces, got {:?}",
            result.namespaces
        );
    }
}

#[cfg(all(test, feature = "native"))]
mod fs_tests {
    //! Loader tests that read real files.
    //!
    //!
    //! A fixture cannot be sealed off from the machine it runs on. `TempDir`
    //! honours `$TMPDIR`, and the walk climbs from there to the filesystem
    //! root, so a fixture inherits every `@types` package installed above
    //! `$TMPDIR`. Planting one `@types` package above `$TMPDIR` broke three
    //! of these cases, and a stray ancestor `@types/node` could satisfy a
    //! positive assertion on its own.
    //!
    //! Two rules make a case read only its own fixture:
    //!
    //! 1. **Assert against a control load.** `namespaces_added_by` loads the
    //!    fixture, loads an empty project in a second temp dir, and returns
    //!    the difference. Both temp dirs sit under `$TMPDIR`, so both see the
    //!    same ancestors, and the ancestors cancel out.
    //! 2. **Give every fixture name a `Tangi` prefix**, so a failure names the
    //!    fixture rather than an installed package.
    //!
    //! Most cases also pin `compilerOptions.types`, which switches
    //! auto-discovery off and reads none of the ancestors at all.

    use super::*;
    use std::fs;
    use tempfile::TempDir;

    /// A minimal TypeScript lib file that declares one namespace.
    const INTL_LIB: &str = "declare namespace TangiIntl {\n\
         interface TangiDateTimeFormat { format(d: string): string; }\n\
     }\n";

    /// An `@types/node` shaped file: a namespace inside `declare global`.
    const NODE_TYPES: &str = "declare global {\n\
         namespace TangiNodeJS {\n\
             interface TangiTimeout { ref(): TangiTimeout; }\n\
         }\n\
     }\n\
     export {};\n";

    /// A tsconfig that asks for one lib file and discovers `@types` itself.
    const TSCONFIG_ES2022: &str = r#"{ "compilerOptions": { "lib": ["es2022"] } }"#;

    /// Build a tsconfig that asks for no lib file and names its `@types`.
    fn tsconfig_types(names: &[&str]) -> String {
        let quoted: Vec<String> = names.iter().map(|n| format!("\"{n}\"")).collect();

        format!(
            r#"{{ "compilerOptions": {{ "lib": [], "types": [{}] }} }}"#,
            quoted.join(", ")
        )
    }

    /// Write every `(relative path, content)` pair into a fresh temp dir.
    fn setup_files(files: &[(&str, &str)]) -> (TempDir, PathBuf) {
        let dir = TempDir::new().unwrap();
        for (name, content) in files {
            let path = dir.path().join(name);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).unwrap();
            }
            fs::write(&path, content).unwrap();
            if name.ends_with("/typescript/lib/lib.es2022.d.ts") {
                fs::write(path.with_file_name("lib.es5.d.ts"), "").unwrap();
            }
        }
        let base = dir.path().to_path_buf();
        (dir, base)
    }

    /// Every namespace the fixture at `base/project` adds, and nothing the
    /// machine contributed on its own.
    ///
    /// `namespaces` is a plain union with no precedence, so an `@types`
    /// package above `$TMPDIR` lands in it whole. The control load runs the
    /// same tsconfig against an empty project in a second temp dir, which
    /// has the same ancestors and none of the fixture, so subtracting it
    /// leaves exactly what the fixture produced.
    fn namespaces_added_by(base: &Path, project: &str, tsconfig: &str) -> HashSet<String> {
        let control_config = format!("{project}/tsconfig.json");
        let (_control_dir, control_base) = setup_files(&[(&control_config, tsconfig)]);
        let control = load_ambient_types(&control_base.join(project))
            .map(|ambient| ambient.namespaces)
            .unwrap_or_default();

        let fixture = load_ambient_types(&base.join(project))
            .expect("the fixture holds a lib dir or an @types package")
            .namespaces;

        fixture.difference(&control).cloned().collect()
    }

    /// The field names of an ambient record type, so a case can tell two
    /// declarations of one name apart.
    fn field_names(ty: &Type) -> Vec<String> {
        match ty {
            Type::Record(fields) => fields.iter().map(|(name, _)| name.clone()).collect(),
            _ => Vec::new(),
        }
    }

    #[test]
    fn workspace_package_loads_the_hoisted_lib_and_types() {
        // npm and pnpm hoist `typescript` and the `@types` packages to the
        // workspace root, and leave the package with a small local
        // `node_modules`. `find_project_dir` stops at that local one, so the
        // loader has to walk up to find either.
        let (_dir, base) = setup_files(&[
            ("node_modules/typescript/lib/lib.es2022.d.ts", INTL_LIB),
            ("node_modules/@types/tangi-node/index.d.ts", NODE_TYPES),
            ("packages/app/node_modules/.bin/placeholder", ""),
            ("packages/app/tsconfig.json", TSCONFIG_ES2022),
        ]);

        let added = namespaces_added_by(&base, "packages/app", TSCONFIG_ES2022);

        assert!(
            added.contains("TangiIntl"),
            "expected the hoisted lib file to load: {added:?}"
        );
        assert!(
            added.contains("TangiNodeJS"),
            "expected the hoisted @types package to load: {added:?}"
        );
    }

    #[test]
    fn nearest_typescript_lib_dir_wins_over_a_farther_one() {
        // A precedence case, not a walk case: it passes without the walk
        // too, because the nearest lib dir is the one the old loader read.
        // It guards the order the walk yields.
        let (_dir, base) = setup_files(&[
            (
                "node_modules/typescript/lib/lib.es2022.d.ts",
                "declare namespace TangiRootOnly { interface A { x: number; } }",
            ),
            (
                "packages/app/node_modules/typescript/lib/lib.es2022.d.ts",
                "declare namespace TangiPinnedOnly { interface A { x: number; } }",
            ),
            ("packages/app/tsconfig.json", TSCONFIG_ES2022),
        ]);

        let added = namespaces_added_by(&base, "packages/app", TSCONFIG_ES2022);

        assert!(
            added.contains("TangiPinnedOnly"),
            "expected the pinned copy to win: {added:?}"
        );
        assert!(
            !added.contains("TangiRootOnly"),
            "expected the workspace root copy to lose: {added:?}"
        );
    }

    #[test]
    fn module_exports_do_not_leak_into_global_scope() {
        let tsconfig = tsconfig_types(&["tangi-exports"]);
        let (_dir, base) = setup_files(&[
            (
                "node_modules/@types/tangi-exports/index.d.ts",
                "export namespace TangiExported { interface Bar { x: number; } }\n\
                 export declare namespace TangiExportDeclared { interface Baz { c: number; } }\n",
            ),
            ("tsconfig.json", &tsconfig),
        ]);

        let added = namespaces_added_by(&base, ".", &tsconfig);

        assert!(!added.contains("TangiExported"));
        assert!(!added.contains("TangiExportDeclared"));
    }

    #[test]
    fn a_namespace_inside_a_string_named_module_is_recorded() {
        // `@types/node` writes `NodeJS` in this shape in six files. A string
        // named module contributes no name of its own, and the walk must
        // still enter it.
        let tsconfig = tsconfig_types(&["tangi-module"]);
        let (_dir, base) = setup_files(&[
            (
                "node_modules/@types/tangi-module/index.d.ts",
                "declare module \"tangi-somepkg\" {\n\
                     global {\n\
                         namespace TangiOnlyInModuleGlobal { interface Deep { q: number; } }\n\
                     }\n\
                 }\n",
            ),
            ("tsconfig.json", &tsconfig),
        ]);

        let added = namespaces_added_by(&base, ".", &tsconfig);

        assert!(
            added.contains("TangiOnlyInModuleGlobal"),
            "expected the walk to enter the module: {added:?}"
        );
        assert!(
            !added.contains("tangi-somepkg"),
            "a string named module is not a namespace: {added:?}"
        );
    }

    #[test]
    fn ambient_interfaces_merge_across_type_packages() {
        let (_dir, base) = setup_files(&[
            (
                "node_modules/@types/tangi-far/index.d.ts",
                "interface TangiCollide { farField: number; }",
            ),
            (
                "packages/app/node_modules/@types/tangi-near/index.d.ts",
                "interface TangiCollide { nearField: number; }",
            ),
            (
                "packages/app/tsconfig.json",
                &tsconfig_types(&["tangi-far", "tangi-near"]),
            ),
        ]);

        let ambient =
            load_ambient_types(&base.join("packages/app")).expect("both packages resolve");

        let collide = ambient
            .types
            .get("TangiCollide")
            .expect("both packages declare `TangiCollide`");
        let fields = field_names(collide);
        assert!(
            fields.iter().any(|f| f == "nearField"),
            "expected the nearest level to define `TangiCollide`, got {fields:?}"
        );
        assert!(
            fields.iter().any(|f| f == "farField"),
            "expected TSRS to merge both declarations, got {fields:?}"
        );
    }

    #[test]
    fn at_types_wins_over_a_nearer_plain_package() {
        // `@types/{name}` beats a plain `{name}` at every level, not only
        // inside one level. tsc resolves it that way.
        let files: [(&str, &str); 3] = [
            (
                "node_modules/@types/tangi-two/index.d.ts",
                "declare namespace TangiFromAtTypes { interface A { x: number; } }",
            ),
            (
                "packages/app/node_modules/tangi-two/index.d.ts",
                "declare namespace TangiFromRuntimePkg { interface A { x: number; } }",
            ),
            ("packages/app/tsconfig.json", ""),
        ];

        // Once with an explicit `types` list, once with auto-discovery. The
        // discovery site reports the name because the root holds
        // `@types/tangi-two`, so the resolution site has to land there too.
        for tsconfig in [tsconfig_types(&["tangi-two"]), TSCONFIG_ES2022.to_string()] {
            let mut with_config = files;
            with_config[2].1 = &tsconfig;
            let (_dir, base) = setup_files(&with_config);

            let added = namespaces_added_by(&base, "packages/app", &tsconfig);

            assert!(
                added.contains("TangiFromAtTypes"),
                "expected the farther @types package to win with {tsconfig}: {added:?}"
            );
            assert!(
                !added.contains("TangiFromRuntimePkg"),
                "expected the nearer plain package to lose with {tsconfig}: {added:?}"
            );
        }
    }
}
