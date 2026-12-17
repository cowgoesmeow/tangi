use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use floe_core::interop::native::Project;
use oxc_allocator::Allocator;
use oxc_codegen::Codegen;
use oxc_isolated_declarations::IsolatedDeclarations;
use oxc_parser::Parser;
use oxc_sourcemap::{SourceMap, SourceMapBuilder};
use oxc_span::SourceType;

use super::{modules, run_checked, success, typecheck};

fn emit(root: &Path, backend: Option<&str>, file: &str) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_floe"));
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
export type Choice = | Count(number) | Empty
export type Row = { class: string, choice: Choice }
export let row(n: number) -> Row = { Row { class: "α", choice: Count(identity(n)) } }
export let score(c: Choice) -> number = {
    match c {
        Count(n) when n > 0 -> n * 2,
        Count(_) -> -1,
        Empty -> 0,
    }
}
export let empty() -> Choice = { Empty }
export let add(input: Result<number, string>) -> Result<number, string> = { Ok(input? + 1) }
"#;
    for backend in [None, Some("oxc")] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(
            root.join("util.fl"),
            "export let identity(value: number) -> number = { value }\n",
        )
        .unwrap();
        fs::write(root.join("main.fl"), source).unwrap();
        for file in ["util.fl", "main.fl"] {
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
    fs::write(root.join("main.fl"), "export let same(x: Option<number>, y: Option<number>) -> boolean = { x == y }\nexport let different(x: Option<boolean>, y: Option<boolean>) -> boolean = { x != y }\n").unwrap();
    success(emit(root, None, "main.fl"));
    let actual = run_checked(
        root,
        "import { same, different } from './main'; console.log(same(null, undefined), same(null, 0), same(0, 0), different(false, null), different(undefined, null));",
    );
    assert_eq!(actual.trim(), "true false true true false");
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
        root.join("main.fl"),
        r#"export type Choice = | Count(number) | Empty
export let identity<T>(arguments: T) -> T = { arguments }
export let make(n: number) -> Choice = { Count(n) }
"#,
    )
    .unwrap();
    success(emit(root, None, "main.fl"));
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
    use floe_core::{checker, codegen::Codegen, parser::Parser};

    let source = "// λ and 𐐀\nexport let label = \"ok\"\nexport let Badge() -> JSX.Element = {\n    <span>{label}</span>\n}\n";
    let program = Parser::new(source).parse_program().unwrap();
    let (_, types, invalid, shadowed) = checker::Checker::new().check_full(&program);
    let typed = checker::lower_to_typed(program, &types, &invalid, &shadowed, &Default::default());
    let output = Codegen::new().generate_mapped(&typed, Path::new("card.fl"), source);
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
fn stack_trace_points_to_original_floe_after_ts_compilation() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let source = "// λ and 𐐀\nexport let crash() -> number = {\n    unreachable\n}\n";
    fs::write(root.join("main.fl"), source).unwrap();
    success(emit(root, None, "main.fl"));
    let ts = fs::read_to_string(root.join("main.ts")).unwrap();
    let encoded = ts.rsplit_once(";base64,").unwrap().1.trim();
    let bytes = base64_simd::STANDARD.decode_to_vec(encoded).unwrap();
    let inner = SourceMap::from_json_string(std::str::from_utf8(&bytes).unwrap()).unwrap();
    let (path, content) = inner.get_source_and_content(0).unwrap();
    assert!(path.ends_with("main.fl"));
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
            && stack.contains("main.fl:3:5"),
        "{stack}"
    );
}

#[test]
fn array_last_emits_strict_code_with_option_runtime_behavior() {
    for backend in [None, Some("oxc")] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(
            root.join("main.fl"),
            "export let last() -> Option<number> = { [1, 2] |> Array.last }\nexport let empty(values: Array<number>) -> Option<number> = { values |> Array.last }\n",
        )
        .unwrap();
        success(emit(root, backend, "main.fl"));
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
        root.join("main.fl"),
        "export let last() -> number = { bogusName(1) }\n",
    )
    .unwrap();
    fs::write(root.join("main.ts"), "previous build").unwrap();
    fs::write(root.join("main.d.fl.ts"), "previous declarations").unwrap();
    let result = emit(root, None, "main.fl");
    assert!(
        !result.status.success() && String::from_utf8_lossy(&result.stderr).contains("E002"),
        "{result:?}"
    );
    assert_eq!(
        fs::read_to_string(root.join("main.ts")).unwrap(),
        "previous build"
    );
    assert_eq!(
        fs::read_to_string(root.join("main.d.fl.ts")).unwrap(),
        "previous declarations"
    );
}
