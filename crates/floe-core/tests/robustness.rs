//! Deterministic, bounded mutation corpus. Run under the local gate's timeout.
use floe_core::analyse::{ModuleInputs, analyse_module};
use floe_core::codegen::Codegen;
use floe_core::diagnostic::Severity;
use floe_core::parser::Parser;

fn exercise(source: &str) -> bool {
    assert!(source.len() <= 8192);
    let module = analyse_module(source, ModuleInputs::default());
    let (_, recovery) = Parser::parse_lossy(source);
    for span in recovery
        .iter()
        .map(|e| e.span)
        .chain(module.diagnostics.iter().map(|d| d.span))
    {
        assert!(
            source.get(span.start..span.end).is_some(),
            "{span:?} outside {source:?}"
        );
    }
    let accepted = !module
        .diagnostics
        .iter()
        .any(|d| d.severity == Severity::Error);
    if accepted {
        assert!(recovery.is_empty(), "{source:?}: {recovery:?}");
        let output = Codegen::new().generate_mapped(
            &module.program,
            std::path::Path::new("mutation.fl"),
            source,
        );
        assert!(!output.code.contains('\0'), "{source:?}");
    }
    accepted
}

#[test]
fn malformed_template_escapes_preserve_following_unicode() {
    for input in [r#"export let text = `\u123λ`"#, r#"export let text = `\λ`"#] {
        let module = analyse_module(input, ModuleInputs::default());
        let output = Codegen::new().preview_lowering(&module.program);
        assert!(output.code.contains('λ'), "{}", output.code);
    }
}

#[test]
fn mutate_syntax_and_types_at_character_boundaries() {
    // Include valid replacements so mutations reach type checking and semantic lowering.
    let seeds = [
        "export let inc(n: number) -> number = { n + 1 }",
        "type Tree = | Leaf | Branch(Tree)\nlet _t = Branch(Leaf)",
        "let _v = [1, 2] |> Array.map((x) -> x + 1)",
        "let _v = match Some(1) { Some(x) -> x, None -> 0 }",
        "typealias Box<T> = Array<T>\nlet _v: Box<number> = [1]",
        "let _label = `café ${1 + 2}`",
        "let _view = <p title=\"a\">{42}</p>",
        "let _bad = match [1] { [x, ..tail] ->",
    ];
    let replacements = [
        "", "{", "\"", "/*", "λ", "\n", "0", "x", "->", "?", "<", "😀", "|>", "(", "}", "\\",
    ];
    let mut accepted = 0;
    let mut rejected = 0;
    for seed in seeds {
        for (i, ch) in seed.char_indices() {
            for replacement in replacements {
                let mut case = String::from(seed);
                case.replace_range(i..i + ch.len_utf8(), replacement);
                // Captured by the test runner; the last input reproduces a panic.
                eprintln!("{case:?}");
                if exercise(&case) {
                    accepted += 1;
                } else {
                    rejected += 1;
                }
            }
        }
    }
    assert!(accepted > 0 && rejected > 0);
    println!("{accepted} accepted, {rejected} rejected");
}

#[test]
fn cyclic_aliases_are_rejected_but_recursive_data_and_nested_types_work() {
    for n in [1, 2, 16, 64] {
        let mut source = String::new();
        for i in 0..n {
            source.push_str(&format!("typealias T{i} = Array<T{}>\n", (i + 1) % n));
        }
        let module = analyse_module(&source, ModuleInputs::default());
        assert!(
            module
                .diagnostics
                .iter()
                .any(|d| d.message.contains("recursive type alias"))
        );
    }
    assert!(exercise(
        "type Tree = | Leaf | Branch(Tree)\nlet _t = Branch(Leaf)"
    ));
    let inner = format!("{}number{}", "Array<".repeat(16), ">".repeat(16));
    assert!(exercise(&format!(
        "export let id(x: {inner}) -> {inner} = {{ x }}"
    )));
}

#[test]
fn depth_is_bounded_even_for_iteratively_parsed_chains() {
    for (prefix, open, close) in [
        ("let x = ", "(", ")"),
        ("let x = ", "-", ""),
        ("let x = ", "1 + ", ""),
        ("let x = a", ".b", ""),
        ("let x = a", " |> f", ""),
        ("let x = ", "<p>", "</p>"),
        ("let x = ", "`${", "}`"),
        ("let x = match t { ", "Some(", ")"),
        ("typealias T = ", "Array<", ">"),
    ] {
        let source = format!("{prefix}{}1{}", open.repeat(1024), close.repeat(1024));
        let errors = Parser::parse(&source).expect_err("must reject excessive nesting");
        assert_eq!(errors.len(), 1, "{open}: {errors:?}");
        assert!(
            errors[0].message.contains("nesting limit"),
            "{open}: {errors:?}"
        );
        assert!(!exercise(&source));
    }
    let chain = " + 1".repeat(30);
    let combined = format!("let x = (1{chain}){chain}");
    let errors = Parser::parse(&combined).expect_err("grouping must not reset tree height");
    assert!(errors[0].message.contains("nesting limit"));
    assert!(exercise(&format!("let _xs = [1{chain}, 1{chain}]")));
    let wide = format!("let _xs = [{}]", "1,".repeat(1000));
    assert!(exercise(&wide));
}
