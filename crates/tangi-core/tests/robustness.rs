//! Deterministic, bounded mutation corpus. Run under the local gate's timeout.
use tangi_core::analyse::{ModuleInputs, analyse_module};
use tangi_core::codegen::Codegen;
use tangi_core::diagnostic::Severity;
use tangi_core::parser::Parser;

#[path = "support/generated_programs.rs"]
mod generated_programs;

#[test]
fn generated_valid_and_malformed_programs_preserve_pipeline_invariants() {
    for seed in generated_programs::seeds() {
        for (case, (expression, _)) in generated_programs::cases(seed).iter().enumerate() {
            let source = format!(
                "{}\nexport fn generated(): number {{ {expression} }}",
                generated_programs::PRELUDE
            );
            eprintln!("TANGI_ROBUSTNESS_SEED={seed} case={case}: {source}");
            assert!(
                exercise(&source),
                "valid generated program rejected: {:?}",
                analyse_module(&source, ModuleInputs::default()).diagnostics
            );
            // Guaranteed syntax failures, including Unicode and EOF recovery.
            // Unlike random mutation, rejection is itself a checked property.
            for suffix in [
                "\nexport const broken = }",
                "\nexport const broken = \"λ",
                "\nexport const broken = match Some(1) { Some(x) ->",
            ] {
                assert!(
                    !exercise(&format!("{source}{suffix}")),
                    "accepted malformed suffix: {suffix:?}"
                );
            }
            let invalid = source.replace("generated(): number", "generated(): string");
            assert!(!exercise(&invalid), "inferred number accepted as string");
        }
    }
}

#[test]
fn pathological_inference_remains_bounded_and_preserves_constraints() {
    for width in [8, 24, 48] {
        let mut source = String::from(
            "fn identity<T>(x: T): T { x }\n\
             fn apply<T, U>(x: T, f: (T) -> U): U { f(x) }\n\
             export fn stress(): number {\nconst v0 = 1\n",
        );
        for index in 1..=width {
            source.push_str(&format!(
                "const v{index} = apply(identity(v{}), (x) => identity(x + 1))\n",
                index - 1
            ));
        }
        source.push_str(&format!("v{width}\n}}"));
        assert!(exercise(&source), "width={width}: {source}");
        assert!(!exercise(
            &source.replace("stress(): number", "stress(): string")
        ));
    }
    // Branching generic applications and heterogeneous tuples exercise repeated
    // substitution without exponentially growing either the input or the types.
    for depth in [2, 4, 8] {
        let mut ty = "number".to_owned();
        let mut value = "1".to_owned();
        for _ in 0..depth {
            ty = format!("({ty}, string)");
            value = format!("pair({value}, \"λ\")");
        }
        let source = format!(
            "fn pair<A, B>(a: A, b: B): (A, B) {{ (a, b) }}\n\
             export fn nested(): {ty} {{ {value} }}"
        );
        assert!(exercise(&source), "depth={depth}: {source}");
        assert!(!exercise(&source.replace("\"λ\"", "true")));
    }
}

#[test]
fn unterminated_strings_are_errors_including_unicode_and_escaped_quotes() {
    for literal in ["\"", "\"λ", "\"λ\\", "\"λ\\\""] {
        assert!(!exercise(&format!("export const text = {literal}")));
    }
    for literal in ["\"\"", "\"λ\"", "\"λ\\\"\""] {
        assert!(exercise(&format!("export const text = {literal}")));
    }
}

#[test]
fn grouped_expressions_ignore_commas_inside_braces_and_brackets() {
    for source in [
        "export fn array(): Array<number> { ([1, 2]) }",
        "export fn choice(): number { (match true { true -> 1, false -> 2 }) }",
        "struct Point { x: number, y: number }\nexport fn point(): Point { (Point { x: 1, y: 2 }) }",
        "export fn tuple(): (Array<number>, number) { ([1, 2], 3) }",
        "export const pair = (<span>[</span>, <span>]</span>)",
        "export const grouped = (<span>a,b</span>)",
    ] {
        assert!(exercise(source), "{source}");
    }
}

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
            std::path::Path::new("mutation.tg"),
            source,
        );
        assert!(!output.code.contains('\0'), "{source:?}");
    }
    accepted
}

#[test]
fn malformed_template_escapes_preserve_following_unicode() {
    for input in [
        r#"export const text = `\u123λ`"#,
        r#"export const text = `\λ`"#,
    ] {
        let module = analyse_module(input, ModuleInputs::default());
        let output = Codegen::new().preview_lowering(&module.program);
        assert!(output.code.contains('λ'), "{}", output.code);
    }
}

#[test]
fn mutate_syntax_and_types_at_character_boundaries() {
    // Include valid replacements so mutations reach type checking and semantic lowering.
    let seeds = [
        "export fn inc(n: number): number { n + 1 }",
        "enum Tree { Leaf, Branch(Tree), }\nconst _t = Branch(Leaf)",
        "const _v = [1, 2] |> Array.map((x) => x + 1)",
        "const _v = match Some(1) { Some(x) -> x, None -> 0 }",
        "type Box<T> = Array<T>\nconst _v: Box<number> = [1]",
        "const _label = `café ${1 + 2}`",
        "const _view = <p title=\"a\">{42}</p>",
        "const _bad = match [1] { [x, ..tail] ->",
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
            source.push_str(&format!("type T{i} = Array<T{}>\n", (i + 1) % n));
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
        "enum Tree { Leaf, Branch(Tree), }\nconst _t = Branch(Leaf)"
    ));
    let inner = format!("{}number{}", "Array<".repeat(16), ">".repeat(16));
    assert!(exercise(&format!(
        "export fn id(x: {inner}): {inner} {{ x }}"
    )));
}

#[test]
fn depth_is_bounded_even_for_iteratively_parsed_chains() {
    for (prefix, open, close) in [
        ("const x = ", "(", ")"),
        ("const x = ", "-", ""),
        ("const x = ", "1 + ", ""),
        ("const x = a", ".b", ""),
        ("const x = a", " |> f", ""),
        ("const x = ", "<p>", "</p>"),
        ("const x = ", "`${", "}`"),
        ("const x = match t { ", "Some(", ")"),
        ("type T = ", "Array<", ">"),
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
    let combined = format!("const x = (1{chain}){chain}");
    let errors = Parser::parse(&combined).expect_err("grouping must not reset tree height");
    assert!(errors[0].message.contains("nesting limit"));
    assert!(exercise(&format!("const _xs = [1{chain}, 1{chain}]")));
    let wide = format!("const _xs = [{}]", "1,".repeat(1000));
    assert!(exercise(&wide));
}
