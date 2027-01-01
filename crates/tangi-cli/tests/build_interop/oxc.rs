use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use oxc_allocator::Allocator;
use oxc_codegen::Codegen;
use oxc_isolated_declarations::IsolatedDeclarations;
use oxc_parser::Parser;
use oxc_sourcemap::{SourceMap, SourceMapBuilder};
use oxc_span::SourceType;
use tangi_core::interop::native::Project;

use super::{modules, run_checked, success, typecheck};

fn emit(root: &Path, backend: Option<&str>, file: &str) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_tangi"));
    command
        .current_dir(root)
        .args(["build", file, "--out-dir", "."]);
    if let Some(backend) = backend {
        command.args(["--backend", backend]);
    }
    command.output().expect("build fixture")
}

#[test]
fn default_and_explicit_oxc_preserve_strict_runtime_and_tagged_abi() {
    let source = r#"import { identity } from "./util"
export enum Choice { Count(number), Empty, }
export struct Row { class: string, choice: Choice }
export fn row(n: number): Row { Row { class: "α", choice: Count(identity(n)) } }
export fn score(c: Choice): number {
    match c {
        Count(n) when n > 0 -> n * 2,
        Count(_) -> -1,
        Empty -> 0,
    }
}
export fn empty(): Choice { Empty }
export fn add(input: Result<number, string>): Result<number, string> { Ok(input? + 1) }
"#;
    for backend in [None, Some("oxc")] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(
            root.join("util.tg"),
            "export fn identity(value: number): number { value }\n",
        )
        .unwrap();
        fs::write(root.join("main.tg"), source).unwrap();
        for file in ["util.tg", "main.tg"] {
            success(emit(root, backend, file));
            let ts = fs::read_to_string(root.join(file).with_extension("ts")).unwrap();
            assert!(!ts.contains("@ts-"), "{ts}");
        }
        let actual = run_checked(
            root,
            r#"import { row, score, empty, add } from './main';
const x = row(4);
console.log(JSON.stringify([x.class, x.choice.__tag, score(x.choice), score(row(0).choice), score(empty()), add({ok:true,value:1}), add({ok:false,error:'e'})]));"#,
        );
        assert_eq!(
            actual.trim(),
            r#"["α","Count",8,-1,0,{"ok":true,"value":2},{"ok":false,"error":"e"}]"#,
            "{backend:?}"
        );
    }
}

#[test]
fn option_equality_handles_nullish_values_without_confusing_false_or_zero() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("main.tg"), "export fn same(x: Option<number | null>, y: Option<number | null>): boolean { x == y }\nexport fn different(x: Option<boolean | null>, y: Option<boolean | null>): boolean { x != y }\n").unwrap();
    success(emit(root, None, "main.tg"));
    let actual = run_checked(
        root,
        "import { same, different } from './main'; console.log(same(null, undefined), same(null, 0), same(0, 0), different(false, null), different(undefined, null));",
    );
    assert_eq!(actual.trim(), "false false true true true");
}

#[test]
fn inferred_call_export_requires_semantic_declaration_emit() {
    let dir = tempfile::tempdir().unwrap();
    let source = "declare function size(): number; export const count = size();";
    let arena = Allocator::default();
    let parsed = Parser::new(&arena, source, SourceType::ts()).parse();
    assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
    let isolated = IsolatedDeclarations::new(&arena, Default::default()).build(&parsed.program);
    assert!(
        isolated
            .errors
            .iter()
            .any(|e| e.to_string().contains("TS9010")),
        "{:?}",
        isolated.errors
    );
    let sources = BTreeMap::from([("main.ts".into(), source.into())]);
    let declarations = Project::open(dir.path())
        .unwrap()
        .emit(&sources, false)
        .unwrap();
    let text = &declarations[Path::new("main.d.ts")];
    assert!(
        text.contains("export declare const count: number"),
        "{text}"
    );
}

#[test]
fn isolated_and_tsrs_declarations_have_the_same_consumer_contract() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("main.tg"),
        r#"export enum Choice { Count(number), Empty, }
export fn identity<T>(arguments: T): T { arguments }
export fn make(n: number): Choice { Count(n) }
"#,
    )
    .unwrap();
    success(emit(root, None, "main.tg"));
    assert_eq!(
        run_checked(
            root,
            "import { make, identity } from './main'; console.log(identity(make(7)).__tag); "
        )
        .trim(),
        "Count"
    );
    let source = fs::read_to_string(root.join("main.ts")).unwrap();
    let arena = Allocator::default();
    let parsed = Parser::new(&arena, &source, SourceType::ts()).parse();
    assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
    let isolated = IsolatedDeclarations::new(&arena, Default::default()).build(&parsed.program);
    assert!(isolated.errors.is_empty(), "{:?}", isolated.errors);
    let sources = BTreeMap::from([("main.ts".into(), source.clone())]);
    let declarations = Project::open(root).unwrap().emit(&sources, false).unwrap();
    fs::create_dir(root.join("tsrs")).unwrap();
    fs::write(
        root.join("tsrs/main.d.ts"),
        declarations.get(Path::new("main.d.ts")).unwrap(),
    )
    .unwrap();
    fs::create_dir(root.join("oxc")).unwrap();
    fs::write(
        root.join("oxc/main.d.ts"),
        Codegen::new().build(&isolated.program).code,
    )
    .unwrap();
    fs::write(
        root.join("consumer.ts"),
        r#"import * as a from './oxc/main';
import * as b from './tsrs/main';
const first: typeof a = b;
const second: typeof b = a;
const left: a.Choice = second.make(first.identity(1));
const right: b.Choice = first.make(second.identity(1));
const literal: 'x' = second.identity('x');
"#,
    )
    .unwrap();
    success(typecheck(root, "consumer.ts"));
    fs::write(root.join("negative.ts"), "import { make, identity } from './oxc/main';\nmake('wrong');\nconst n: number = identity('wrong');").unwrap();
    let errors = typecheck(root, "negative.ts");
    let text = String::from_utf8_lossy(&errors.stdout);
    assert!(
        !errors.status.success() && text.contains("TS2345") && text.contains("TS2322"),
        "{errors:?}"
    );
}

#[test]
fn mapped_jsx_keeps_esm_and_the_expression_origin_after_earlier_items() {
    use tangi_core::{checker, codegen::Codegen, parser::Parser};

    let source = "// λ and 𐐀\nexport const label = \"ok\"\nexport fn Badge(): JSX.Element {\n    <span>{label}</span>\n}\n";
    let program = Parser::new(source).parse_program().unwrap();
    let (_, types, invalid, shadowed) = checker::Checker::new().check_full(&program);
    let typed = checker::lower_to_typed(program, &types, &invalid, &shadowed, &Default::default());
    let output = Codegen::new().generate_mapped(&typed, Path::new("card.tg"), source);
    let code = output.code;
    assert!(
        code.starts_with("import type { JSX } from \"react\";"),
        "{code}"
    );
    assert!(code.contains("export function Badge"), "{code}");
    let start = code.find("<span>").unwrap();
    let prefix = &code[..start];
    let line = prefix.lines().count() as u32 - 1;
    let col = prefix.rsplit('\n').next().unwrap().encode_utf16().count() as u32;
    let encoded = code.rsplit_once(";base64,").unwrap().1.trim();
    let bytes = base64_simd::STANDARD.decode_to_vec(encoded).unwrap();
    let map = SourceMap::from_json_string(std::str::from_utf8(&bytes).unwrap()).unwrap();
    let token = map
        .lookup_token(&map.generate_lookup_table(), line, col)
        .unwrap();
    assert_eq!((token.get_src_line(), token.get_src_col()), (3, 4));
}

#[test]
fn stack_trace_points_to_original_tangi_after_ts_compilation() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let source = "// λ and 𐐀\nexport fn crash(): number {\n    unreachable\n}\n";
    fs::write(root.join("main.tg"), source).unwrap();
    success(emit(root, None, "main.tg"));
    let ts = fs::read_to_string(root.join("main.ts")).unwrap();
    let encoded = ts.rsplit_once(";base64,").unwrap().1.trim();
    let bytes = base64_simd::STANDARD.decode_to_vec(encoded).unwrap();
    let inner = SourceMap::from_json_string(std::str::from_utf8(&bytes).unwrap()).unwrap();
    let (path, content) = inner.get_source_and_content(0).unwrap();
    assert!(path.ends_with("main.tg"));
    assert_eq!(content.as_ref(), source);
    success(
        Command::new("node")
            .current_dir(root)
            .arg(modules().join("typescript/bin/tsc"))
            .args([
                "--strict",
                "--target",
                "es2022",
                "--module",
                "node16",
                "--sourceMap",
                "main.ts",
            ])
            .output()
            .unwrap(),
    );
    // tsc writes a JS -> TS map but doesn't consume inline input maps.
    let map_file = root.join("main.js.map");
    let outer = SourceMap::from_json_string(&fs::read_to_string(&map_file).unwrap()).unwrap();
    let table = inner.generate_lookup_table();
    let mut composed = SourceMapBuilder::default();
    let id = composed.set_source_and_content(path, content);
    for token in outer.get_tokens() {
        if let Some(original) =
            inner.lookup_token(&table, token.get_src_line(), token.get_src_col())
        {
            composed.add_token(
                token.get_dst_line(),
                token.get_dst_col(),
                original.get_src_line(),
                original.get_src_col(),
                Some(id),
                None,
            );
        }
    }
    fs::write(map_file, composed.into_sourcemap().to_json_string()).unwrap();
    let output = Command::new("node")
        .current_dir(root)
        .args(["--enable-source-maps", "-e", "require('./main').crash()"])
        .output()
        .unwrap();
    let stack = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success()
            && stack.contains("Error: unreachable")
            && stack.contains("main.tg:3:5"),
        "{stack}"
    );
}

fn remapped_frames(stack: &str, filename: &str, map: &SourceMap) -> Vec<(String, u32)> {
    let marker = format!("{filename}:");
    let positions: Vec<_> = stack
        .lines()
        .filter_map(|line| {
            let (_, position) = line.rsplit_once(&marker)?;
            let mut parts = position.split(':');
            let row = parts.next()?.parse::<u32>().ok()?.checked_sub(1)?;
            let column = parts
                .next()?
                .trim_end_matches(|c: char| !c.is_ascii_digit())
                .parse::<u32>()
                .ok()?
                .checked_sub(1)?;
            Some((row, column))
        })
        .collect();
    // The documented fallback uses Node's public SourceMap API, independent of
    // the compiler's own map consumer and Bun's native stack renderer.
    let output = success(
        Command::new("node")
            .args([
                "--input-type=module",
                "-e",
                r#"
import { SourceMap } from "node:module";
const map = new SourceMap(JSON.parse(process.argv[1]));
const frames = JSON.parse(process.argv[2]).map(([line, column]) => {
    const entry = map.findEntry(line, column);
    return [entry.originalSource, entry.originalLine + 1];
});
console.log(JSON.stringify(frames));
"#,
            ])
            .arg(map.to_json_string())
            .arg(serde_json::to_string(&positions).unwrap())
            .output()
            .unwrap(),
    );
    serde_json::from_str(&output).unwrap()
}

#[test]
fn multi_file_async_match_pipe_failures_retain_names_and_original_lines() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("package.json"), r#"{"type":"module"}"#).unwrap();
    fs::create_dir(root.join("src")).unwrap();
    fs::write(
        root.join("src/worker.tg"),
        "// λ and 𐐀\nexport fn explode(value: number): number {\n    match value {\n        1 -> unreachable,\n        _ -> value,\n    }\n}\nexport fn unused(): string { \"UNUSED_DEBUG_SENTINEL\" }\n",
    )
    .unwrap();
    fs::write(
        root.join("src/main.tg"),
        "import { explode } from \"./worker\"\nasync fn prepare(value: number): number { value }\nexport async fn run(): number {\n    (1 |> prepare |> await) |> explode\n    // Keep the call frame on the pipe, not this trailing comment.\n}\n",
    )
    .unwrap();
    success(
        Command::new(env!("CARGO_BIN_EXE_tangi"))
            .current_dir(root)
            .args(["build", "src", "--emit", "js", "--out-dir", "dist"])
            .output()
            .unwrap(),
    );
    fs::write(
        root.join("driver.js"),
        "import { run } from './dist/main.js';\nawait run();\n",
    )
    .unwrap();
    let node = Command::new("node")
        .current_dir(root)
        .args(["--enable-source-maps", "driver.js"])
        .output()
        .unwrap();
    let stack = String::from_utf8_lossy(&node.stderr);
    assert!(!node.status.success(), "{stack}");
    assert!(stack.contains("Error: unreachable"), "{stack}");
    assert!(stack.contains("worker.tg:4:"), "{stack}");
    assert!(stack.contains("main.tg:4:"), "{stack}");
    assert!(
        stack.contains("explode") && stack.contains("run"),
        "{stack}"
    );
    let bun_executable = std::env::var_os("TANGI_TEST_BUN").unwrap_or_else(|| "bun".into());
    let bun = Command::new(&bun_executable)
        .current_dir(root)
        .arg("driver.js")
        .output()
        .unwrap();
    let stack = String::from_utf8_lossy(&bun.stderr);
    assert!(!bun.status.success(), "{stack}");
    for (file, expected) in [("worker", 4), ("main", 4)] {
        let map = SourceMap::from_json_string(
            &fs::read_to_string(root.join(format!("dist/{file}.js.map"))).unwrap(),
        )
        .unwrap();
        let frames = remapped_frames(&stack, &format!("{file}.js"), &map);
        assert!(
            frames
                .iter()
                .any(|(source, line)| source.ends_with(&format!("{file}.tg")) && *line == expected),
            "{stack}\n{frames:?}"
        );
    }

    success(
        Command::new(env!("CARGO_BIN_EXE_tangi"))
            .current_dir(root)
            .args(["build", "src", "--out-dir", "generated"])
            .output()
            .unwrap(),
    );
    fs::write(
        root.join("driver.js"),
        "import { run } from './generated/src/main.ts';\nawait run();\n",
    )
    .unwrap();
    // esbuild consumes inline input maps while bundling. Execute its actual
    // output in both hosts, including the tree-shaken export surface.
    success(
        Command::new(modules().join(".bin/esbuild"))
            .current_dir(root)
            .args([
                "--bundle",
                "driver.js",
                "--platform=node",
                "--format=esm",
                "--sourcemap=inline",
                "--outfile=bundle.js",
            ])
            .output()
            .unwrap(),
    );
    let bundled = fs::read_to_string(root.join("bundle.js")).unwrap();
    assert!(!bundled.contains("UNUSED_DEBUG_SENTINEL"), "{bundled}");
    for (host, executable) in [
        ("node", std::ffi::OsStr::new("node")),
        ("bun", bun_executable.as_os_str()),
    ] {
        let output = Command::new(executable)
            .current_dir(root)
            .args(["--enable-source-maps", "bundle.js"])
            .output()
            .unwrap();
        let stack = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{host}: {stack}");
        assert!(stack.contains("unreachable"), "{host}: {stack}");
        if host == "node" {
            assert!(stack.contains("worker.tg:4:"), "{host}: {stack}");
            assert!(stack.contains("main.tg:4:"), "{host}: {stack}");
            assert!(
                stack.contains("explode") && stack.contains("run"),
                "{host}: {stack}"
            );
        } else {
            let encoded = bundled.rsplit_once(";base64,").unwrap().1.trim();
            let bytes = base64_simd::STANDARD.decode_to_vec(encoded).unwrap();
            let map = SourceMap::from_json_string(std::str::from_utf8(&bytes).unwrap()).unwrap();
            let frames = remapped_frames(&stack, "bundle.js", &map);
            assert!(
                frames
                    .iter()
                    .any(|(source, line)| source.ends_with("worker.tg") && *line == 4),
                "{stack}\n{frames:?}"
            );
            assert!(
                frames
                    .iter()
                    .any(|(source, line)| source.ends_with("main.tg") && *line == 4),
                "{stack}\n{frames:?}"
            );
        }
    }
}

#[test]
fn structured_conditional_and_fallible_branches_keep_runtime_origins() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("package.json"), r#"{"type":"module"}"#).unwrap();
    let source = r#"// λ and 𐐀: generated columns must not shift later origins.
export fn conditional(flag: boolean): number {
    if flag {
        const selected = 1
        unreachable
    } else {
        const selected = 2
        unreachable
    }
}
export fn fallible(flag: boolean, next: () -> Option<number>): Option<number> {
    Some(if flag {
        const selected = next()?
        unreachable
    } else {
        const selected = next()?
        unreachable
    })
}
"#;
    fs::write(root.join("branches.tg"), source).unwrap();
    success(
        Command::new(env!("CARGO_BIN_EXE_tangi"))
            .current_dir(root)
            .env("TANGI_INLINE_SOURCES", "1")
            .args(["build", "branches.tg", "--emit", "js", "--out-dir", "dist"])
            .output()
            .unwrap(),
    );
    let map = SourceMap::from_json_string(
        &fs::read_to_string(root.join("dist/branches.js.map")).unwrap(),
    )
    .unwrap();
    let (path, content) = map.get_source_and_content(0).unwrap();
    assert!(path.ends_with("branches.tg"), "{path}");
    assert_eq!(content.as_ref(), source);

    // Both selected arms must report their own statement, not the enclosing
    // function, conditional, Some constructor or a synthesized return.
    // Throwing from next also exercises the call lifted for `?`, independently
    // of the statement reached after successful propagation.
    let cases = [
        ("conditional(true)", 5, "unreachable"),
        ("conditional(false)", 8, "unreachable"),
        (
            "fallible(true, () => { throw new Error('next failed'); })",
            13,
            "next failed",
        ),
        (
            "fallible(false, () => { throw new Error('next failed'); })",
            16,
            "next failed",
        ),
        ("fallible(true, () => 1)", 14, "unreachable"),
        ("fallible(false, () => 1)", 17, "unreachable"),
    ];
    let bun_executable = std::env::var_os("TANGI_TEST_BUN").unwrap_or_else(|| "bun".into());
    for (expression, line, message) in cases {
        fs::write(
            root.join("driver.js"),
            format!(
                "import {{ conditional, fallible }} from './dist/branches.js';\n{expression};\n"
            ),
        )
        .unwrap();
        let node = Command::new("node")
            .current_dir(root)
            .args(["--enable-source-maps", "driver.js"])
            .output()
            .unwrap();
        let stack = String::from_utf8_lossy(&node.stderr);
        assert!(!node.status.success(), "{expression}: {stack}");
        assert!(stack.contains(message), "{expression}: {stack}");
        assert!(
            stack.contains(&format!("branches.tg:{line}:")),
            "{expression}: {stack}"
        );
        let function = if expression.starts_with("conditional") {
            "conditional"
        } else {
            "fallible"
        };
        assert!(
            stack
                .lines()
                .any(|frame| frame.contains(function)
                    && frame.contains(&format!("branches.tg:{line}:"))),
            "{expression}: {stack}"
        );

        let bun = Command::new(&bun_executable)
            .current_dir(root)
            .arg("driver.js")
            .output()
            .unwrap();
        let stack = String::from_utf8_lossy(&bun.stderr);
        assert!(!bun.status.success(), "{expression}: {stack}");
        assert!(stack.contains(message), "{expression}: {stack}");
        let frames = remapped_frames(&stack, "branches.js", &map);
        assert!(
            frames
                .iter()
                .any(|(source, actual)| source.ends_with("branches.tg") && *actual == line),
            "{expression}: {stack}\n{frames:?}"
        );
    }
    // A genuinely absent value must still propagate before the branch's
    // unreachable statement, rather than merely carrying a plausible map.
    fs::write(
        root.join("driver.js"),
        "import { fallible } from './dist/branches.js';\nfor (const flag of [true, false]) {\n  if (fallible(flag, () => undefined) !== undefined) throw new Error('absence did not propagate');\n}\n",
    )
    .unwrap();
    for executable in [std::ffi::OsStr::new("node"), bun_executable.as_os_str()] {
        success(
            Command::new(executable)
                .current_dir(root)
                .arg("driver.js")
                .output()
                .unwrap(),
        );
    }
}

#[test]
fn published_maps_keep_relative_nested_source_identity_across_cached_builds() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("package.json"), r#"{"type":"module"}"#).unwrap();
    for folder in ["left", "right"] {
        fs::create_dir_all(root.join("src").join(folder)).unwrap();
        fs::write(
            root.join(format!("src/{folder}/worker.tg")),
            format!("// {folder}\nexport fn crash(): number {{\n    unreachable\n}}\n"),
        )
        .unwrap();
    }
    let build = |mode: &str, output: &str| {
        success(
            Command::new(env!("CARGO_BIN_EXE_tangi"))
                .current_dir(root)
                .args(["build", "src", "--emit", mode, "--out-dir", output])
                .output()
                .unwrap(),
        );
    };
    build("js", "dist");
    let left = fs::read(root.join("dist/left/worker.js.map")).unwrap();
    for folder in ["left", "right"] {
        let file = root.join(format!("dist/{folder}/worker.js.map"));
        let json = fs::read_to_string(&file).unwrap();
        assert!(!json.contains(root.to_str().unwrap()), "{json}");
        let map = SourceMap::from_json_string(&json).unwrap();
        let source = map.get_source(0).unwrap();
        assert!(!Path::new(source.as_ref()).is_absolute(), "{json}");
        assert_eq!(
            file.parent()
                .unwrap()
                .join(source.as_ref())
                .canonicalize()
                .unwrap(),
            root.join(format!("src/{folder}/worker.tg"))
                .canonicalize()
                .unwrap(),
        );
        let output = Command::new("node")
            .current_dir(root)
            .args(["--enable-source-maps", "--input-type=module", "-e"])
            .arg(format!(
                "import {{ crash }} from './dist/{folder}/worker.js'; crash();"
            ))
            .output()
            .unwrap();
        let stack = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{stack}");
        assert!(
            stack.contains(&format!("src/{folder}/worker.tg:3:")),
            "{stack}"
        );
    }
    build("js", "dist");
    assert_eq!(
        fs::read(root.join("dist/left/worker.js.map")).unwrap(),
        left
    );
    fs::write(
        root.join("src/right/worker.tg"),
        "// right changed\n\nexport fn crash(): number {\n    unreachable\n}\n",
    )
    .unwrap();
    build("js", "dist");
    assert_eq!(
        fs::read(root.join("dist/left/worker.js.map")).unwrap(),
        left
    );
    let output = Command::new("node")
        .current_dir(root)
        .args(["--enable-source-maps", "--input-type=module", "-e"])
        .arg("import { crash } from './dist/right/worker.js'; crash();")
        .output()
        .unwrap();
    let stack = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{stack}");
    assert!(stack.contains("src/right/worker.tg:4:"), "{stack}");
    build("ts", "generated");
    for folder in ["left", "right"] {
        let file = root.join(format!("generated/src/{folder}/worker.ts"));
        let code = fs::read_to_string(&file).unwrap();
        let encoded = code.rsplit_once(";base64,").unwrap().1.trim();
        let bytes = base64_simd::STANDARD.decode_to_vec(encoded).unwrap();
        let json = std::str::from_utf8(&bytes).unwrap();
        assert!(!json.contains(root.to_str().unwrap()), "{json}");
        let map = SourceMap::from_json_string(json).unwrap();
        let source = map.get_source(0).unwrap();
        assert!(!Path::new(source.as_ref()).is_absolute(), "{json}");
        assert_eq!(
            file.parent()
                .unwrap()
                .join(source.as_ref())
                .canonicalize()
                .unwrap(),
            root.join(format!("src/{folder}/worker.tg"))
                .canonicalize()
                .unwrap(),
        );
    }
    build("ts", "watch-out");
    build("ts", "clean-out");
    for folder in ["left", "right"] {
        for extension in ["ts", "d.tg.ts"] {
            let file = format!("src/{folder}/worker.{extension}");
            assert_eq!(
                fs::read(root.join("watch-out").join(&file)).unwrap(),
                fs::read(root.join("clean-out").join(&file)).unwrap(),
                "{file}",
            );
        }
    }
    assert_eq!(
        fs::read(root.join("watch-out/.tangi-manifest.json")).unwrap(),
        fs::read(root.join("clean-out/.tangi-manifest.json")).unwrap(),
    );
}

#[test]
fn peer_inline_maps_preserve_each_original_source_and_its_content() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("package.json"), r#"{"type":"module"}"#).unwrap();
    fs::create_dir_all(root.join("src/generated")).unwrap();
    fs::create_dir_all(root.join("originals/left")).unwrap();
    fs::create_dir_all(root.join("originals/right")).unwrap();
    let left = "// left original\nexport fn failA(): number {\n    unreachable\n}\n";
    let right = "// right original\n\n\nexport fn failB(): number {\n    unreachable\n}\n";
    fs::write(root.join("originals/left/original.tg"), left).unwrap();
    fs::write(root.join("originals/right/original.tg"), right).unwrap();
    fs::write(
        root.join("src/main.tg"),
        "import { failA, failB } from \"./generated/peer\"\nexport fn first(): number { failA() }\nexport fn second(): number { failB() }\n",
    )
    .unwrap();
    let write_peer = |left: &str| {
        let mut map = SourceMapBuilder::default();
        let first = map.set_source_and_content("left/original.tg", left);
        let second = map.set_source_and_content("right/original.tg", right);
        map.add_token(0, 0, 1, 0, Some(first), None);
        map.add_token(1, 4, 2, 4, Some(first), None);
        map.add_token(3, 0, 3, 0, Some(second), None);
        map.add_token(4, 4, 4, 4, Some(second), None);
        let mut json: serde_json::Value =
            serde_json::from_str(&map.into_sourcemap().to_json_string()).unwrap();
        json["sourceRoot"] = serde_json::json!("../../originals/");
        let encoded = base64_simd::STANDARD
            .encode_to_string(serde_json::to_string(&json).unwrap().as_bytes());
        fs::write(
            root.join("src/generated/peer.ts"),
            format!("export function failA(): number {{\n    throw new Error('left failure');\n}}\nexport function failB(): number {{\n    throw new Error('right failure');\n}}\n//# sourceMappingURL=data:application/json;base64,{encoded}\n"),
        )
        .unwrap();
    };
    let build = || {
        success(
            Command::new(env!("CARGO_BIN_EXE_tangi"))
                .current_dir(root)
                .env("TANGI_INLINE_SOURCES", "1")
                .args(["build", "src", "--emit", "js", "--out-dir", "dist"])
                .args(["--dependencies", "emit"])
                .output()
                .unwrap(),
        );
    };
    write_peer(left);
    build();
    let file = root.join("dist/generated/peer.js.map");
    let original_map = fs::read(&file).unwrap();
    let map = SourceMap::from_json_string(std::str::from_utf8(&original_map).unwrap()).unwrap();
    for (index, folder, content) in [(0, "left", left), (1, "right", right)] {
        let (source, actual) = map.get_source_and_content(index).unwrap();
        assert_eq!(actual.as_ref(), content);
        assert_eq!(
            file.parent()
                .unwrap()
                .join(source.as_ref())
                .canonicalize()
                .unwrap(),
            root.join(format!("originals/{folder}/original.tg"))
                .canonicalize()
                .unwrap(),
        );
    }
    for (function, folder, line) in [("first", "left", 3), ("second", "right", 5)] {
        let output = Command::new("node")
            .current_dir(root)
            .args(["--enable-source-maps", "--input-type=module", "-e"])
            .arg(format!(
                "import {{ {function} }} from './dist/main.js'; {function}();"
            ))
            .output()
            .unwrap();
        let stack = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{stack}");
        assert!(
            stack.contains(&format!("originals/{folder}/original.tg:{line}:")),
            "{stack}",
        );
    }
    build();
    assert_eq!(fs::read(&file).unwrap(), original_map);
    let changed = left.replace("left original", "left source changed");
    fs::write(root.join("originals/left/original.tg"), &changed).unwrap();
    write_peer(&changed);
    build();
    let map = SourceMap::from_json_string(&fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(map.get_source_content(0).unwrap().as_ref(), changed);
    assert_eq!(map.get_source_content(1).unwrap().as_ref(), right);
}

#[test]
fn absolute_output_directory_keeps_source_identity() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("package.json"), r#"{"type":"module"}"#).unwrap();
    fs::create_dir(root.join("src")).unwrap();
    fs::write(
        root.join("src/main.tg"),
        "export fn crash(): number {\n    unreachable\n}\n",
    )
    .unwrap();
    // On Windows this is an ordinary drive path, while compiler originals are
    // canonicalized verbatim paths. The two forms must share a map root.
    let output = tangi_core::environment::absolute(&root.join("absolute-out"));
    success(
        Command::new(env!("CARGO_BIN_EXE_tangi"))
            .current_dir(root)
            .args(["build", "src", "--emit", "js", "--out-dir"])
            .arg(&output)
            .output()
            .unwrap(),
    );
    let map = SourceMap::from_json_string(&fs::read_to_string(output.join("main.js.map")).unwrap())
        .unwrap();
    assert_eq!(map.get_source(0).unwrap().as_ref(), "../src/main.tg");
    let result = Command::new("node")
        .current_dir(root)
        .args(["--enable-source-maps", "--input-type=module", "-e"])
        .arg("import { crash } from './absolute-out/main.js'; crash();")
        .output()
        .unwrap();
    let stack = String::from_utf8_lossy(&result.stderr);
    assert!(!result.status.success(), "{stack}");
    assert!(stack.contains("src/main.tg:2:"), "{stack}");
}

#[test]
fn array_last_emits_strict_code_with_option_runtime_behavior() {
    for backend in [None, Some("oxc")] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(
            root.join("main.tg"),
            "export fn last(): Option<number> { [1, 2] |> Array.last }\nexport fn empty(values: Array<number>): Option<number> { values |> Array.last }\n",
        )
        .unwrap();
        success(emit(root, backend, "main.tg"));
        let actual = run_checked(
            root,
            "import { last, empty } from './main'; const value: number | null | undefined = last(); console.log(value, empty([]) == null, empty([0]));",
        );
        assert_eq!(actual.trim(), "2 true 0");
    }
}

#[test]
fn invalid_input_does_not_overwrite_previous_outputs() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("main.tg"),
        "export fn last(): number { bogusName(1) }\n",
    )
    .unwrap();
    fs::write(root.join("main.ts"), "previous build").unwrap();
    fs::write(root.join("main.d.tg.ts"), "previous declarations").unwrap();
    let result = emit(root, None, "main.tg");
    assert!(
        !result.status.success() && String::from_utf8_lossy(&result.stderr).contains("E002"),
        "{result:?}"
    );
    assert_eq!(
        fs::read_to_string(root.join("main.ts")).unwrap(),
        "previous build"
    );
    assert_eq!(
        fs::read_to_string(root.join("main.d.tg.ts")).unwrap(),
        "previous declarations"
    );
}
