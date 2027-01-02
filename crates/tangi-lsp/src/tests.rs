use std::collections::HashMap;

#[path = "foreign_completion_tests.rs"]
mod foreign_completion_tests;

#[path = "class_contract_tests.rs"]
mod class_contract_tests;

use super::completion::*;
use super::completions::{
    detect_match_context, is_in_jsx_tag, jsx_attribute_completions, lambda_event_completions,
    match_arm_snippet,
};
use super::goto_def::import_path_at_offset;
use super::handlers::end_position;
use super::index::*;
use super::*;

use tangi_core::analyse::{self, ModuleInputs};
use tangi_core::diagnostic::{self as tangi_diag, Severity};
use tangi_core::parser::Parser;
use tangi_core::parser::ast::*;

/// Run analyse on a source string and return a SymbolIndex built off the
/// typed program. Tests use this instead of `SymbolIndex::build(&program)`
/// now that the index walks the typed AST.
fn build_index(source: &str) -> SymbolIndex {
    let program = Parser::new(source).parse_program().unwrap();
    let analysed = analyse::analyse_parsed(program, ModuleInputs::default());
    SymbolIndex::build(
        &analysed.program,
        &analysed.name_types,
        &analysed.name_type_map,
    )
}

#[test]
fn primitive_parse_editor_types_preserve_results_and_error_members() {
    let source = "fn inspect(text: string, error: ParseError) {\nconst decimal = Number.parse(text)\nconst integer = Number.parseInteger(text)\nconst large = BigInt.parse(text)\nconst flag = Boolean.parse(text)\nconst message = error.message\nmessage\n}";
    let analysed = analyse::analyse_module(source, ModuleInputs::default());
    assert!(!analysed.diagnostics.iter().any(|d| d.severity == Severity::Error), "{:?}", analysed.diagnostics);
    let index = build_index(source);
    let visible = index.completions_at(source.rfind("message").unwrap());
    for (name, ty) in [("decimal", "number"), ("integer", "number"), ("large", "bigint"), ("flag", "boolean")] {
        let symbol = visible.iter().find(|symbol| symbol.name == name).expect("parsed binding");
        assert!(symbol.detail.contains("Result") && symbol.detail.contains(ty) && symbol.detail.contains("ParseError"), "{:?}", symbol.detail);
    }
    let symbol = visible.iter().find(|symbol| symbol.name == "message").expect("error message binding");
    assert!(symbol.detail.contains("string"), "{:?}", symbol.detail);
}

#[test]
fn contract_completion_scopes_result_to_each_postcondition() {
    let source = "fn identity(value: number): number\nrequires value >= 0\nensures result == value\ninvariant value >= 0\nensures result >= value\n{ value }\nconst outside = 0";
    let index = build_index(source);
    for offset in [source.find("result ==").unwrap() + 3, source.find("result >=").unwrap() + 3] {
        let visible = index.completions_at(offset);
        assert!(visible.iter().any(|symbol| symbol.name == "value"));
        assert!(visible.iter().any(|symbol| symbol.name == "result" && symbol.detail == "result: number"));
    }
    for offset in [
        source.find("value >=").unwrap() + 3,
        source.rfind("value >=").unwrap() + 3,
        source.find("{ value").unwrap() + 5,
        source.find("outside").unwrap(),
    ] {
        assert!(!index.completions_at(offset).iter().any(|symbol| symbol.name == "result"));
    }
}

#[test]
fn property_completion_keeps_parameters_and_locals_inside_the_property() {
    let source = "property \"identity\" (sample: number,) {\nconst once = sample\nassert once == sample\n}\nconst outside = 0";
    let index = build_index(source);
    let visible = index.completions_at(source.find("once ==").unwrap() + 3);
    assert!(visible.iter().any(|symbol| symbol.name == "sample" && symbol.detail.contains("number")));
    assert!(visible.iter().any(|symbol| symbol.name == "once"));
    let outside = index.completions_at(source.find("outside").unwrap());
    assert!(!outside.iter().any(|symbol| symbol.name == "sample" || symbol.name == "once"));
}

#[test]
fn pattern_admissibility_editor_diagnostics_preserve_nested_ranges() {
    for (ty, pattern, offending, message) in [
        ("number", "Ready(n)", "Ready(n)", "does not belong to type"),
        ("State", "Other(n)", "Other(n)", "does not belong to type"),
        ("Array<number>", "[true, .._]", "true", "boolean literal pattern"),
        ("(number, string)", "(a, b, c)", "(a, b, c)", "tuple pattern has"),
        ("Row", "{ count: true }", "true", "boolean literal pattern"),
        ("string", "1..3", "1..3", "number range pattern"),
    ] {
        let source = format!(
            "enum State {{ Ready(number), Empty, }}\ntype Row = {{ count: number }}\nfn inspect(value: {ty}) {{\nmatch value {{ {pattern} -> 0, _ -> 1 }}\n}}"
        );
        let analysed = analyse::analyse_module(&source, ModuleInputs::default());
        let diagnostics = TangiLsp::convert_diagnostics(&source, &analysed.diagnostics);
        let diagnostic = diagnostics.iter()
            .find(|d| d.message.contains(message))
            .unwrap_or_else(|| panic!("{source}: {diagnostics:?}"));
        let start = source.find(&format!("{pattern} ->")).unwrap()
            + pattern.find(offending).unwrap();
        assert_eq!(diagnostic.range, offset_to_range(&source, start, start + offending.len()));
        assert_eq!(diagnostic.severity, Some(tower_lsp::lsp_types::DiagnosticSeverity::ERROR));
        assert!(diagnostic.code.is_some(), "{diagnostic:?}");
    }
}

#[test]
fn match_guard_editor_diagnostic_targets_non_boolean_guard() {
    let source = "fn invalid() {\nmatch 1 { value when \"yes\" -> value, _ -> 0 }\n}";
    let analysed = analyse::analyse_module(source, ModuleInputs::default());
    let diagnostics = TangiLsp::convert_diagnostics(source, &analysed.diagnostics);
    let diagnostic = diagnostics.iter()
        .find(|d| d.message.contains("match guard must be boolean"))
        .expect("guard diagnostic");
    assert_eq!(diagnostic.range.start.line, 1);
    assert_eq!(diagnostic.range.start.character, 21);
    assert_eq!(diagnostic.severity, Some(tower_lsp::lsp_types::DiagnosticSeverity::ERROR));
}

#[test]
fn collect_error_editor_diagnostic_targets_incompatible_unwrap() {
    let source = "fn invalid(a: Result<number, string>, b: Result<number, number>) {\ncollect { const first = a? b? }\n}";
    let analysed = analyse::analyse_module(source, ModuleInputs::default());
    let diagnostics = TangiLsp::convert_diagnostics(source, &analysed.diagnostics);
    let diagnostic = diagnostics.iter()
        .find(|d| d.message.contains("collect has incompatible error types"))
        .expect("collect error diagnostic");
    assert_eq!(diagnostic.range.start.line, 1);
    assert_eq!(diagnostic.severity, Some(tower_lsp::lsp_types::DiagnosticSeverity::ERROR));
}

#[test]
fn tuple_pattern_editor_diagnostic_targets_nested_pattern() {
    let source = "fn invalid(value: (number, string)) {\nmatch value { ((a, b), c) -> 0 }\n}";
    let analysed = analyse::analyse_module(source, ModuleInputs::default());
    let diagnostics = TangiLsp::convert_diagnostics(source, &analysed.diagnostics);
    let diagnostic = diagnostics.iter()
        .find(|d| d.message.contains("tuple pattern used on non-tuple"))
        .expect("nested tuple diagnostic");
    assert_eq!(diagnostic.range.start.line, 1);
    assert_eq!(diagnostic.range.start.character, 15);
    assert_eq!(diagnostic.severity, Some(tower_lsp::lsp_types::DiagnosticSeverity::ERROR));
}

#[test]
fn required_undefined_editor_diagnostic_targets_the_real_field() {
    use tangi_core::interop::{DtsExport, FunctionParam, ObjectField, TsType};
    let source = "import { mixed } from \"sdk\"\nconst result = mixed({ label: None, required: None })";
    let mut inputs = ModuleInputs::default();
    inputs.externs.dts_imports.insert("sdk".into(), vec![DtsExport {
        name: "mixed".into(),
        ts_type: TsType::Function {
            params: vec![FunctionParam {
                ty: TsType::Object(vec![
                    ObjectField { name: "label".into(), ty: TsType::Primitive("string".into()), optional: true },
                    ObjectField { name: "required".into(), ty: TsType::Undefined, optional: false },
                ]),
                optional: false,
            }],
            return_type: Box::new(TsType::Primitive("boolean".into())),
        },
    }]);
    let analysed = analyse::analyse_module(source, inputs);
    let diagnostics = TangiLsp::convert_diagnostics(source, &analysed.diagnostics);
    let mismatch = diagnostics.iter().find(|d| d.message.contains("field mismatch")).expect("field diagnostic");
    assert_eq!(mismatch.range.start.line, 1);
    assert!(mismatch.message.contains("`required`: expected `undefined`"), "{mismatch:?}");
    assert!(mismatch.message.contains("typed TypeScript wrapper"), "{mismatch:?}");
    for name in ["toString", "toLocaleString", "valueOf"] {
        assert!(!mismatch.message.contains(name), "{mismatch:?}");
    }
}

#[test]
fn shorthand_callback_editor_diagnostics() {
    for (body, valid) in [
        (
            "const _r: Array<number> = users |> Array.map(.id + 1)",
            true,
        ),
        ("const _r = users |> Array.find(.active && true)", true),
        ("const _r = users |> Array.find(.active || false)", true),
        ("const _r = users |> Array.find(.active && 42)", false),
        (
            "fn lookup(id: Option<number>): Option<User> { users |> Array.find(.id == id?) }",
            false,
        ),
        (
            "fn lookup(pending: Promise<boolean>): Option<User> { users |> Array.find(.active && (pending |> await)) }",
            false,
        ),
    ] {
        let source = format!(
            "struct User {{ id: number, active: boolean }}\nconst users = [User {{ id: 1, active: true }}]\n{body}"
        );
        let program = Parser::new(&source).parse_program().unwrap();
        let analysed = analyse::analyse_parsed(program, ModuleInputs::default());
        let diagnostics = TangiLsp::convert_diagnostics(&source, &analysed.diagnostics);
        let errors: Vec<_> = diagnostics
            .iter()
            .filter(|d| d.severity == Some(tower_lsp::lsp_types::DiagnosticSeverity::ERROR))
            .collect();
        assert_eq!(errors.is_empty(), valid, "{body}: {diagnostics:?}");
        if !valid {
            assert!(
                errors.iter().any(|d| d.range.start.line == 2),
                "{diagnostics:?}"
            );
        }
    }
}

#[test]
fn imported_generic_private_fields_use_producer_scope_in_editor_diagnostics() {
    use tangi_core::resolve::{ResolveCache, TsconfigPaths, resolve_imports_cached};

    let path = std::env::temp_dir().join("tangi-private-generic-editor/main.tg");
    let producer = path.parent().unwrap().join("producer.tg");
    let dependency = "type Detail = { label: string }\ntype Meta = { detail: Detail }\ntype Box<T> = { value: T, meta: Meta }\nexport fn read(box: Box<string>): string { box.value }";
    for (payload, valid) in [
        ("{ detail: { label: \"producer\" } }", true),
        ("{ detail: 42 }", false),
    ] {
        let source = format!(
            "import {{ read }} from \"./producer\"\ntype Meta = {{ detail: number }}\nconst _result = read({{ value: \"ok\", meta: {payload} }})"
        );
        let program = Parser::new(&source).parse_program().unwrap();
        let (resolved_imports, _) = resolve_imports_cached(
            &path,
            &program,
            &TsconfigPaths::default(),
            &mut ResolveCache::new(),
            |candidate| (candidate == producer).then_some(dependency),
        );
        let analysed = analyse::analyse_parsed(
            program,
            ModuleInputs {
                resolved_imports,
                ..ModuleInputs::default()
            },
        );
        let diagnostics = TangiLsp::convert_diagnostics(&source, &analysed.diagnostics);
        let errors: Vec<_> = diagnostics
            .iter()
            .filter(|d| d.severity == Some(tower_lsp::lsp_types::DiagnosticSeverity::ERROR))
            .collect();
        assert_eq!(errors.is_empty(), valid, "{diagnostics:?}");
        if !valid {
            assert!(errors.iter().any(|d| d.range.start.line == 2));
            assert!(!errors.iter().any(|d| d.message.contains("unknown type")));
        }
    }
}

#[test]
fn imported_generic_signatures_isolate_producers_in_editor_diagnostics() {
    use tangi_core::resolve::{ResolveCache, TsconfigPaths, resolve_imports_cached};

    let path = std::env::temp_dir().join("tangi-private-producers-editor/main.tg");
    let a = path.parent().unwrap().join("a.tg");
    let b = path.parent().unwrap().join("b.tg");
    let barrel_path = path.parent().unwrap().join("barrel.tg");
    let chain_path = path.parent().unwrap().join("chain.tg");
    let producer_a = "struct Meta { label: string }\ntype BoxA<T> = { value: T, meta: Meta }\nexport fn readA(box: BoxA<string>): string { box.value }";
    let producer_b = "struct Meta { label: number }\ntype BoxB<T> = { value: T, meta: Meta }\nexport fn readB(box: BoxB<string>): string { box.value }";
    for imports in [
        "import { readA } from \"./a\"\nimport { readB } from \"./b\"",
        "import { readB } from \"./b\"\nimport { readA } from \"./a\"",
    ] {
        let barrel = imports.replace("import", "export");
        for imports in [
            imports,
            "import { readA, readB } from \"./barrel\"",
            "import { forwardedA as readA, readB } from \"./chain\"",
        ] {
            for (label_a, label_b, valid) in [
                ("\"a\"", "42", true),
                ("42", "42", false),
                ("\"a\"", "\"a\"", false),
            ] {
                let source = format!(
                    "{imports}\nconst _a = readA({{ value: \"ok\", meta: {{ label: {label_a} }} }})\nconst _b = readB({{ value: \"ok\", meta: {{ label: {label_b} }} }})"
                );
                let program = Parser::new(&source).parse_program().unwrap();
                let (resolved_imports, _) = resolve_imports_cached(
                    &path,
                    &program,
                    &TsconfigPaths::default(),
                    &mut ResolveCache::new(),
                    |candidate| {
                        if candidate == a {
                            Some(producer_a)
                        } else if candidate == b {
                            Some(producer_b)
                        } else if candidate == barrel_path {
                            Some(barrel.as_str())
                        } else if candidate == chain_path {
                            Some("export { readA as forwardedA, readB } from \"./barrel\"")
                        } else {
                            None
                        }
                    },
                );
                let analysed = analyse::analyse_parsed(
                    program,
                    ModuleInputs {
                        resolved_imports,
                        ..ModuleInputs::default()
                    },
                );
                let diagnostics = TangiLsp::convert_diagnostics(&source, &analysed.diagnostics);
                assert_eq!(
                    !diagnostics.iter().any(
                        |d| d.severity == Some(tower_lsp::lsp_types::DiagnosticSeverity::ERROR)
                    ),
                    valid,
                    "{diagnostics:?}"
                );
            }
        }
    }
}

#[test]
fn branching_generic_expansion_reports_an_editor_diagnostic() {
    let mut nested = "number".to_string();
    for _ in 0..25 {
        nested = format!("Pair<{nested}>");
    }
    let source = format!(
        "type Pair<T> = {{ left: T, right: T }}\nfn identity(value: {nested}): {nested} {{ value }}"
    );
    let analysed = analyse::analyse_module(&source, ModuleInputs::default());
    let diagnostics = TangiLsp::convert_diagnostics(&source, &analysed.diagnostics);
    assert!(
        diagnostics
            .iter()
            .any(|d| d.message.contains("structural complexity budget") && d.range.start.line == 1),
        "{diagnostics:?}"
    );
}

#[test]
fn array_index_erased_option_reports_editor_diagnostic_through_aliases() {
    let source = "type Maybe = Option<number>\ntype Values = Array<Maybe>\nfn get(xs: Values) { xs[0] }";
    let analysed = analyse::analyse_module(source, ModuleInputs::default());
    let diagnostics = TangiLsp::convert_diagnostics(source, &analysed.diagnostics);
    assert!(
        diagnostics
            .iter()
            .any(|d| d.message.contains("cannot distinguish") && d.range.start.line == 2),
        "{diagnostics:?}"
    );
    let valid = "export fn get(xs: Array<number>): Option<number> { xs[0] }\nexport fn tuple(xs: (Option<number>, number)): Option<number> { xs[0] }";
    let analysed = analyse::analyse_module(valid, ModuleInputs::default());
    assert!(
        analysed.diagnostics.is_empty(),
        "{:?}",
        analysed.diagnostics
    );
}

#[test]
fn generic_record_diagnostics_reject_bad_payload_without_unbound_parameter() {
    let source = "type Box<T> = { value: T }\nconst good: Box<string> = { value: \"ok\" }\nconst bad: Box<number> = { value: \"wrong\" }";
    let analysed = analyse::analyse_module(source, ModuleInputs::default());
    let diagnostics = TangiLsp::convert_diagnostics(source, &analysed.diagnostics);
    assert!(
        !diagnostics
            .iter()
            .any(|d| d.message.contains("unknown type")),
        "{diagnostics:?}"
    );
    assert!(
        diagnostics
            .iter()
            .any(|d| d.message.contains("number") && d.message.contains("\"wrong\"")),
        "{diagnostics:?}"
    );
}

#[test]
fn diagnostic_batch_preserves_unsorted_unicode_ranges() {
    let source = "const a = \"😀\";\r\nconst b = \"é\";\n";
    let spans = [
        (source.len(), source.len()),
        (11, 12),
        (0, 3),
        (18, 27),
        (0, 3),
    ];
    let diagnostics: Vec<_> = spans
        .iter()
        .map(|&(start, end)| {
            tangi_diag::Diagnostic::error(
                "example",
                tangi_core::lexer::span::Span::new(start, end, 0, 0),
            )
        })
        .collect();
    let converted = TangiLsp::convert_diagnostics(source, &diagnostics);
    for (diagnostic, &(start, end)) in converted.iter().zip(&spans) {
        assert_eq!(diagnostic.range, offset_to_range(source, start, end));
    }
}

#[test]
fn type_mismatches_preserve_offending_values_and_actionable_help() {
    let source = "fn take(value: number): number { value }\nconst assigned: number = \"bad\"\nfn returned(): number { \"wrong\" }\nconst called = take(\"argument\")\n";
    let analysed = analyse::analyse_module(source, ModuleInputs::default());
    let diagnostics = TangiLsp::convert_diagnostics(source, &analysed.diagnostics);
    for (value, context, help) in [
        ("\"bad\"", "binding annotation", "change the annotation"),
        (
            "\"wrong\"",
            "function `returned`",
            "change the return annotation",
        ),
        (
            "\"argument\"",
            "argument 1 to `take`",
            "parameter's expected type",
        ),
    ] {
        let diagnostic = diagnostics
            .iter()
            .find(|diagnostic| diagnostic.message.contains(context))
            .expect("missing contextual mismatch");
        let start = source.find(value).unwrap();
        assert_eq!(
            diagnostic.range,
            offset_to_range(source, start, start + value.len())
        );
        assert!(diagnostic.message.contains("`number`"), "{diagnostic:?}");
        assert!(
            diagnostic.message.contains(if value == "\"bad\"" { "found `\"bad\"`" } else { "found `string`" }),
            "{diagnostic:?}"
        );
        assert!(diagnostic.message.contains(help), "{diagnostic:?}");
        assert!(!diagnostic.message.contains("Some("), "{diagnostic:?}");
        assert!(!diagnostic.message.contains("await"), "{diagnostic:?}");
    }
}

#[test]
fn type_mismatches_pin_named_and_partial_arguments_to_the_value() {
    for source in [
        "fn take(first: number, second: string): number { first }\nconst bad = take(second: \"ok\", first: \"bad\")",
        "fn take(first: number, second: string): number { first }\nconst bad = take(\"bad\", _)",
    ] {
        let analysed = analyse::analyse_module(source, ModuleInputs::default());
        let diagnostics = TangiLsp::convert_diagnostics(source, &analysed.diagnostics);
        let diagnostic = diagnostics
            .iter()
            .find(|d| d.message.contains("found `string`"))
            .unwrap();
        let start = source.find("\"bad\"").unwrap();
        assert_eq!(diagnostic.range, offset_to_range(source, start, start + 5));
        assert!(
            diagnostic.message.contains("expected `number`"),
            "{diagnostic:?}"
        );
    }
}

#[test]
fn type_mismatches_only_suggest_option_wrapping_for_compatible_payloads() {
    for (value, wrapping) in [("1", true), ("\"bad\"", false)] {
        let source = format!("const value: Option<number> = {value}");
        let analysed = analyse::analyse_module(&source, ModuleInputs::default());
        let diagnostic = analysed
            .diagnostics
            .iter()
            .find(|d| d.code.as_deref() == Some("E001"))
            .unwrap();
        assert_eq!(
            diagnostic.message.contains("Some(...)"),
            wrapping,
            "{diagnostic:?}"
        );
        assert!(
            diagnostic.message.contains("expected `Option<number>`"),
            "{diagnostic:?}"
        );
        assert!(diagnostic.message.contains("found `"), "{diagnostic:?}");
    }
}

#[test]
fn template_interpolation_diagnostics_retain_editor_range() {
    let source = "const text = `😀\n${`nested ${1 +}`}`";
    let (_, errors) = Parser::parse_lossy(source);
    assert!(!errors.is_empty());
    for error in errors {
        let range = offset_to_range(source, error.span.start, error.span.end);
        assert_eq!(range.start.line, 1);
        assert!(range.start.character >= 12, "{range:?}");
        assert!(range.end.character <= 15, "{range:?}");
    }
}

#[test]
fn imported_union_alias_diagnostics_keep_payload_checks() {
    use tangi_core::interop::{DtsExport, TsType};
    let source = "import { Status as State } from \"sdk\"\nfn identity(value: State): State { value }\nconst bad = identity(true)";
    let mut inputs = ModuleInputs::default();
    inputs.externs.dts_imports.insert(
        "sdk".into(),
        vec![DtsExport {
            name: "Status".into(),
            ts_type: TsType::Union(vec![
                TsType::Primitive("string".into()),
                TsType::Primitive("number".into()),
            ]),
        }],
    );
    let analysed = analyse::analyse_module(source, inputs);
    let diagnostics = TangiLsp::convert_diagnostics(source, &analysed.diagnostics);
    assert!(
        !diagnostics
            .iter()
            .any(|d| d.message.contains("is a value, not a type")),
        "{diagnostics:?}"
    );
    assert!(
        diagnostics
            .iter()
            .any(|d| d.message.contains("found `true`") && d.range.start.line == 2),
        "{diagnostics:?}"
    );
}

#[test]
fn relative_ts_result_pattern_diagnostics_preserve_direct_import_semantics() {
    use tangi_core::interop::{DtsExport, TsType};
    let source = r#"import { person } from "./person"
fn name(): string {
    match person() {
        Ok(p) -> p.name,
        Err(_) -> "missing",
    }
}
"#;
    let mut inputs = ModuleInputs::default();
    inputs.externs.dts_imports.insert(
        "./person".into(),
        vec![DtsExport {
            name: "person".into(),
            ts_type: TsType::Function {
                params: vec![],
                return_type: Box::new(TsType::Named("Person".into())),
            },
        }],
    );
    let analysed = analyse::analyse_module(source, inputs);
    let errors: Vec<_> = analysed
        .diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .collect();
    assert_eq!(errors.len(), 2, "{errors:?}");
    for (diagnostic, pattern) in errors.iter().zip(["Ok(p)", "Err(_)"]) {
        assert!(
            diagnostic.message.contains("does not belong to type"),
            "{diagnostic:?}"
        );
        assert_eq!(&source[diagnostic.span.start..diagnostic.span.end], pattern);
    }
}

#[test]
fn offset_to_position_first_line() {
    let source = "const x = 42";
    let pos = offset_to_position(source, 6);
    assert_eq!(pos.line, 0);
    assert_eq!(pos.character, 6);
}

#[test]
fn offset_to_position_second_line() {
    let source = "const x = 42\nconst y = 10";
    let pos = offset_to_position(source, 21);
    assert_eq!(pos.line, 1);
    assert_eq!(pos.character, 8);
}

#[test]
fn offset_to_range_basic() {
    let source = "const x = 42";
    let range = offset_to_range(source, 6, 7);
    assert_eq!(range.start.line, 0);
    assert_eq!(range.start.character, 6);
    assert_eq!(range.end.line, 0);
    assert_eq!(range.end.character, 7);
}

#[test]
fn position_to_offset_roundtrip() {
    let source = "hello\nworld\nfoo";
    let offset = position_to_offset(source, Position::new(1, 3));
    assert_eq!(offset, 9);
}

#[test]
fn utf16_positions_after_astral_characters() {
    let source = "\"😀é\"; value\nnext";
    let start = source.find("value").unwrap();
    assert_eq!(offset_to_position(source, start), Position::new(0, 7));
    assert_eq!(position_to_offset(source, Position::new(0, 7)), start);
    assert_eq!(
        word_at_offset(source, position_to_offset(source, Position::new(0, 8))),
        "value"
    );
    assert_eq!(
        offset_to_range(source, start, start + 5).end,
        Position::new(0, 12)
    );
    assert_eq!(position_to_offset(source, Position::new(0, 2)), 1);
    assert_eq!(
        position_to_offset(source, Position::new(0, 99)),
        source.find('\n').unwrap()
    );
    assert_eq!(
        position_to_offset(source, Position::new(1, 2)),
        source.find("next").unwrap() + 2
    );
}

#[test]
fn word_at_offset_basic() {
    let source = "const hello = 42";
    assert_eq!(word_at_offset(source, 6), "hello");
    assert_eq!(word_at_offset(source, 8), "hello");
}

#[test]
fn word_at_offset_at_boundary() {
    let source = "const x = 42";
    assert_eq!(word_at_offset(source, 0), "const");
}

#[test]
fn word_prefix_at_offset_partial() {
    let source = "const hel";
    assert_eq!(word_prefix_at_offset(source, source.len()), "hel");
}

#[test]
fn word_prefix_at_offset_empty() {
    let source = "let ";
    assert_eq!(word_prefix_at_offset(source, 4), "");
}

#[test]
fn invalid_binding_produces_parse_error() {
    let source = "const = 42";
    let parse_result = Parser::new(source).parse_program();
    assert!(parse_result.is_err());
    let errs = parse_result.unwrap_err();
    let tangi_diags = tangi_diag::from_parse_errors(&errs);
    assert!(!tangi_diags.is_empty());
    assert_eq!(tangi_diags[0].severity, Severity::Error);
}

#[test]
fn reserved_named_imports_index_local_names() {
    let source = "import { type, type as arkType, default as factory } from \"pkg\"\n\
                  export fn build() { (type(\"string\"), arkType(\"number\"), factory()) }";
    let index = build_index(source);
    for name in ["type", "arkType", "factory"] {
        let symbols = index.find_by_name(name);
        assert_eq!(symbols.len(), 1, "{name}");
        assert!(symbols[0].detail.contains("from \"pkg\""));
    }
    assert!(index.find_by_name("default").is_empty());
    let errors = Parser::new("import { default as class } from \"pkg\"")
        .parse_program()
        .unwrap_err();
    let diagnostics = tangi_diag::from_parse_errors(&errors);
    assert!(diagnostics.iter().any(|diagnostic| {
        diagnostic.severity == Severity::Error && diagnostic.message.contains("class")
    }));
}

#[test]
fn symbol_index_function() {
    let source = "fn add(a: number, b: number): number { a + b }";
    let index = build_index(source);
    let syms = index.find_by_name("add");
    assert_eq!(syms.len(), 1);
    assert_eq!(syms[0].kind, SymbolKind::FUNCTION);
    assert_eq!(
        syms[0].detail, "fn add(a: number, b: number): number",
        "function detail should use a colon for the return type"
    );
    let pair = build_index("fn pair(): (number, number) { (1, 2) }");
    assert_eq!(
        pair.find_by_name("pair")[0].detail,
        "fn pair(): (number, number)"
    );
}

#[test]
fn symbol_index_function_no_return_type() {
    let source = "fn greet(name: string) { Console.log(name) }";
    let index = build_index(source);
    let syms = index.find_by_name("greet");
    assert_eq!(syms.len(), 1);
    assert_eq!(
        syms[0].detail, "fn greet(name: string): ()",
        "function without return type should show the checker's inferred return"
    );
}

#[test]
fn symbol_index_exported_function() {
    let source = "export fn hello(): string { \"hi\" }";
    let index = build_index(source);
    let syms = index.find_by_name("hello");
    assert_eq!(syms.len(), 1);
    assert_eq!(syms[0].detail, "export fn hello(): string",);
}

#[test]
fn symbol_index_const() {
    let source = "const x = 42";
    let index = build_index(source);
    let syms = index.find_by_name("x");
    assert_eq!(syms.len(), 1);
    assert_eq!(syms[0].kind, SymbolKind::CONSTANT);
}

#[test]
fn symbol_index_type() {
    let source = "struct User { name: string, age: number }";
    let index = build_index(source);
    let syms = index.find_by_name("User");
    assert_eq!(syms.len(), 1);
    assert_eq!(syms[0].kind, SymbolKind::TYPE_PARAMETER);
}

#[test]
fn symbol_index_import() {
    let source = r#"import { useState } from "react""#;
    let index = build_index(source);
    let syms = index.find_by_name("useState");
    assert_eq!(syms.len(), 1);
    assert_eq!(syms[0].import_source.as_deref(), Some("react"));
}

#[test]
fn symbol_index_union_variants() {
    let source = "enum Color { Red, Green, Blue, }";
    let index = build_index(source);
    assert_eq!(index.find_by_name("Color").len(), 1);
    assert_eq!(index.find_by_name("Red").len(), 1);
    assert_eq!(index.find_by_name("Green").len(), 1);
    assert_eq!(index.find_by_name("Blue").len(), 1);
}

#[test]
fn type_expr_to_string_named() {
    let ty: TypeExpr = TypeExpr {
        kind: TypeExprKind::Named {
            name: "string".to_string(),
            type_args: vec![],
            bounds: vec![],
        },
        span: tangi_core::lexer::span::Span::new(0, 0, 1, 1),
    };
    assert_eq!(type_expr_to_string(&ty), "string");
}

#[test]
fn type_expr_to_string_generic() {
    let ty: TypeExpr = TypeExpr {
        kind: TypeExprKind::Named {
            name: "Result".to_string(),
            bounds: vec![],
            type_args: vec![
                TypeExpr {
                    kind: TypeExprKind::Named {
                        name: "User".to_string(),
                        type_args: vec![],
                        bounds: vec![],
                    },
                    span: tangi_core::lexer::span::Span::new(0, 0, 1, 1),
                },
                TypeExpr {
                    kind: TypeExprKind::Named {
                        name: "Error".to_string(),
                        type_args: vec![],
                        bounds: vec![],
                    },
                    span: tangi_core::lexer::span::Span::new(0, 0, 1, 1),
                },
            ],
        },
        span: tangi_core::lexer::span::Span::new(0, 0, 1, 1),
    };
    assert_eq!(type_expr_to_string(&ty), "Result<User, Error>");
}

// ── Pipe-aware completion tests ────────────────────────

#[test]
fn pipe_context_detected() {
    assert!(is_pipe_context("users |> ", 9));
    assert!(is_pipe_context("users |>  ", 10));
    assert!(is_pipe_context("x |> f() |> ", 12));
    assert!(!is_pipe_context("const x = 42", 10));
    assert!(!is_pipe_context("const x = |", 9));
}

#[test]
fn pipe_context_with_prefix() {
    // User typed "users |> fi" — cursor is at offset 11
    // The prefix would be "fi", and before that is "|> "
    let source = "users |> fi";
    // is_pipe_context checks before the prefix starts
    assert!(is_pipe_context(&source[..9], 9)); // "users |> "
}

#[test]
fn base_type_name_simple() {
    assert_eq!(base_type_name("string"), "string");
    assert_eq!(base_type_name("number"), "number");
}

#[test]
fn base_type_name_generic() {
    assert_eq!(base_type_name("Array<User>"), "Array");
    assert_eq!(base_type_name("Option<string>"), "Option");
    assert_eq!(base_type_name("Result<User, Error>"), "Result");
}


#[test]
fn pipe_compatible_same_type() {
    assert!(is_pipe_compatible("Array<T>", "Array<User>"));
    assert!(is_pipe_compatible("string", "string"));
    assert!(is_pipe_compatible("Option<T>", "Option<number>"));
}

#[test]
fn pipe_compatible_generic_param() {
    // Single-letter type params match anything
    assert!(is_pipe_compatible("T", "string"));
    assert!(is_pipe_compatible("A", "Array<User>"));
}

#[test]
fn pipe_incompatible_types() {
    assert!(!is_pipe_compatible("string", "number"));
    assert!(!is_pipe_compatible("Array<T>", "Option<T>"));
}


#[test]
fn function_symbol_stores_first_param_type() {
    // Concrete types only — the index sources `first_param_type` from the
    // checker's resolved signature, so unbound generics like `T` without a
    // declared type parameter would surface as `<error>`.
    let source = "fn head(arr: Array<number>): number { 0 }";
    let index = build_index(source);
    let syms = index.find_by_name("head");
    assert_eq!(syms.len(), 1);
    assert_eq!(
        syms[0].first_param_type.as_deref().map(|t| t.to_string()),
        Some("Array<number>".to_string())
    );
}

// ── Integration tests on jsx_component.tg ──────────────

fn jsx_component_source() -> &'static str {
    r#"import { useState, JSX } from "react"

export fn Counter(): JSX.Element {
    const (_count, setCount) = useState(0)

    <div>
        <h1>Count</h1>
        <button onClick={setCount}>Increment</button>
    </div>
}"#
}

fn build_index_and_types(source: &str) -> (SymbolIndex, HashMap<String, String>) {
    let program = Parser::new(source).parse_program().unwrap();
    let analysed = analyse::analyse_parsed(program, ModuleInputs::default());
    let index = SymbolIndex::build(
        &analysed.program,
        &analysed.name_types,
        &analysed.name_type_map,
    );
    (index, analysed.name_types)
}

#[test]
fn jsx_fixture_all_symbols_indexed() {
    let (index, _) = build_index_and_types(jsx_component_source());
    let all_names: Vec<&str> = index.symbols.iter().map(|s| s.name.as_str()).collect();
    println!("All indexed symbols: {:?}", all_names);

    // Imports
    assert!(
        !index.find_by_name("useState").is_empty(),
        "useState not indexed"
    );
    assert!(!index.find_by_name("JSX").is_empty(), "JSX not indexed");

    // Function
    assert!(
        !index.find_by_name("Counter").is_empty(),
        "Counter not indexed"
    );

    // Destructured variables
    assert!(
        !index.find_by_name("_count").is_empty(),
        "_count not indexed"
    );
    assert!(
        !index.find_by_name("setCount").is_empty(),
        "setCount not indexed"
    );
}

#[test]
fn jsx_fixture_hover_on_destructured_var() {
    let (index, _) = build_index_and_types(jsx_component_source());

    // Hover on _count should work
    let syms = index.find_by_name("_count");
    assert!(!syms.is_empty(), "_count should be found for hover");
    assert!(
        syms[0].detail.contains("_count"),
        "detail should mention _count, got: {}",
        syms[0].detail
    );

    // Hover on setCount should work
    let syms = index.find_by_name("setCount");
    assert!(!syms.is_empty(), "setCount should be found for hover");
    assert!(
        syms[0].detail.contains("setCount"),
        "detail should mention setCount, got: {}",
        syms[0].detail
    );
}

#[test]
fn jsx_fixture_goto_def_setcount_from_jsx() {
    let source = jsx_component_source();
    let (index, _) = build_index_and_types(source);

    // Find the offset of setCount in onClick={setCount} (line 8)
    let jsx_setcount_offset = source.find("onClick={setCount}").unwrap() + "onClick={".len();
    let word = word_at_offset(source, jsx_setcount_offset);
    assert_eq!(
        word, "setCount",
        "should extract 'setCount' from JSX attribute"
    );

    // find_by_name should find it
    let syms = index.find_by_name("setCount");
    assert!(!syms.is_empty(), "setCount should be in index");

    // The definition's span should NOT contain the JSX usage offset
    let sym = &syms[0];
    let cursor_in_def = jsx_setcount_offset >= sym.start && jsx_setcount_offset <= sym.end;
    assert!(
        !cursor_in_def,
        "JSX usage offset {} should NOT be inside definition span {}..{} (go-to-def would skip it!)",
        jsx_setcount_offset, sym.start, sym.end
    );
}

#[test]
fn jsx_fixture_hover_on_usestate() {
    let (index, _) = build_index_and_types(jsx_component_source());
    let syms = index.find_by_name("useState");
    assert!(!syms.is_empty());
    assert!(syms[0].detail.contains("useState"));
}

#[test]
fn jsx_fixture_type_map_has_counter() {
    let (_, type_map) = build_index_and_types(jsx_component_source());
    println!("Type map: {:?}", type_map);
    assert!(
        type_map.contains_key("Counter"),
        "Counter should be in type map"
    );
}

// ── Hover type display tests (#180) ─────────────────────────

/// Simulate hover: look up symbol by name and read the pre-enriched
/// `Symbol.detail` — the same string the LSP handler renders.
fn simulate_hover(source: &str, name: &str) -> Option<String> {
    let (index, _) = build_index_and_types(source);
    let syms = index.find_by_name(name);
    syms.first().map(|s| s.detail.clone())
}

#[test]
fn hover_record_destructuring_function_parameter_alias() {
    let source = "type User = { name: string, age: number }\n\
        fn greet({ name: display, age }: User): string { display }";
    let detail = simulate_hover(source, "display").expect("alias is indexed");
    assert!(detail.contains("string"), "{detail}");
    let (index, _) = build_index_and_types(source);
    assert!(!index.find_by_name("name").iter().any(|symbol|
        symbol.kind == tower_lsp::lsp_types::SymbolKind::VARIABLE), "field key is not a local binding");
    assert!(index.find_by_name("_display_age").is_empty(), "synthetic parameter is hidden");
    let analysis = analyse::analyse_module(source, ModuleInputs::default());
    let use_offset = source.rfind("display").unwrap();
    let definition = analysis.references.definition_at_offset(use_offset).expect("alias definition");
    let binding_offset = source.find("display").unwrap();
    assert_eq!((definition.start, definition.end), (binding_offset, binding_offset + "display".len()));
    assert!(analysis.references.find_references(definition).iter()
        .any(|reference| reference.start == use_offset));
}

#[test]
fn hover_destructured_const_shows_type() {
    let source = r#"
import { useState } from "react"
export fn App(): JSX.Element {
    const (input, setInput) = useState("")
    <div>{input}</div>
}
"#;
    let (index, type_map) = build_index_and_types(source);
    eprintln!("TYPE MAP: {:?}", type_map);
    let syms = index.find_by_name("input");
    eprintln!(
        "SYMBOLS for input: {:?}",
        syms.iter()
            .map(|s| (&s.name, &s.detail, s.kind, &s.import_source))
            .collect::<Vec<_>>()
    );
    let hover = simulate_hover(source, "input");
    let detail = hover.unwrap();
    eprintln!("HOVER for destructured input: {detail}");
}

#[test]
fn hover_simple_const_debug() {
    let source = r#"const pee = "test""#;
    let hover = simulate_hover(source, "pee");
    assert!(hover.is_some());
    let detail = hover.unwrap();
    eprintln!("HOVER for pee: {detail}");
    assert!(
        detail == "const pee: \"test\"",
        "should show string literal type, got: {detail}"
    );
}

#[test]
fn shadow_error_in_checker() {
    let source = r#"
const x = 5
const x = 10
"#;
    let (_index, _type_map) = build_index_and_types(source);
    let (diags, _, _, _) = tangi_core::checker::Checker::new().check_with_types(
        &tangi_core::parser::Parser::new(source)
            .parse_program()
            .unwrap(),
    );
    eprintln!(
        "SHADOW DIAGS: {:?}",
        diags.iter().map(|d| &d.message).collect::<Vec<_>>()
    );
    assert!(
        diags.iter().any(|d| d.message.contains("already defined")),
        "should have shadowing error"
    );
}

#[test]
fn hover_const_shows_inferred_type() {
    // const without explicit type annotation should show inferred type
    let hover = simulate_hover("const x = 42", "x");
    assert!(hover.is_some());
    let detail = hover.unwrap();
    assert!(
        detail == "const x: 42",
        "hover for const x = 42 should show its literal type, got: {detail}"
    );
}

#[test]
fn hover_const_with_annotation_shows_annotation() {
    // const with explicit type annotation should show the annotation
    let hover = simulate_hover("const x: number = 42", "x");
    assert!(hover.is_some());
    let detail = hover.unwrap();
    assert!(
        detail.contains("number"),
        "hover for annotated let should show type, got: {detail}"
    );
}

#[test]
fn hover_const_string_shows_type() {
    let hover = simulate_hover(r#"const msg = "hello""#, "msg");
    assert!(hover.is_some());
    let detail = hover.unwrap();
    assert!(
        detail == "const msg: \"hello\"",
        "hover for const msg should show its literal type, got: {detail}"
    );
}

#[test]
fn hover_const_bool_shows_type() {
    let hover = simulate_hover("const flag = true", "flag");
    assert!(hover.is_some());
    let detail = hover.unwrap();
    assert!(
        detail == "const flag: true",
        "hover for const flag should show its literal type, got: {detail}"
    );
}

#[test]
fn hover_function_shows_signature() {
    let hover = simulate_hover("fn add(a: number, b: number): number { a + b }", "add");
    assert!(hover.is_some());
    let detail = hover.unwrap();
    assert!(
        detail.contains("fn add"),
        "hover for function should show signature, got: {detail}"
    );
    assert!(
        detail.contains("number"),
        "hover for function should show types, got: {detail}"
    );
}

#[test]
fn hover_const_function_value_shows_type() {
    // A const assigned to a function call should show the inferred return type
    let source = r#"
fn getNum(): number { 42 }
const result = getNum()
"#;
    let hover = simulate_hover(source, "result");
    assert!(hover.is_some());
    let detail = hover.unwrap();
    assert!(
        detail.contains("number"),
        "hover for const result = getNum() should show inferred type 'number', got: {detail}"
    );
}

#[test]
fn hover_fn_with_return_type_shows_it() {
    // A function with explicit return type should show it
    let hover = simulate_hover("fn double(x: number): number { x * 2 }", "double");
    assert!(hover.is_some());
    let detail = hover.unwrap();
    assert!(
        detail.contains(": number"),
        "hover for fn with return type should show it, got: {detail}"
    );
}

#[test]
fn hover_fn_without_return_type_skips_unresolved() {
    // When the checker can't fully resolve the return type, don't show ?T variables
    let hover = simulate_hover("fn double(x: number) { x * 2 }", "double");
    assert!(hover.is_some());
    let detail = hover.unwrap();
    assert!(
        !detail.contains("?T"),
        "hover should not show unresolved type variables, got: {detail}"
    );
}

#[test]
fn unannotated_const_detail_includes_inferred_type() {
    // Symbol detail is enriched with the checker's inferred type at build
    // time so hover renders `Symbol.detail` directly without a separate
    // enrichment pass.
    let source = "const x = 42";
    let (index, type_map) = build_index_and_types(source);
    let syms = index.find_by_name("x");
    assert_eq!(syms.len(), 1);
    assert_eq!(syms[0].detail, "const x: 42");
    assert_eq!(type_map.get("x").map(|s| s.as_str()), Some("42"));
}

#[test]
fn hover_nested_const_shows_type() {
    // Reproduces #583: const inside nested fn shows no type on hover
    let source = r#"
fn outer() {
    fn inner() {
        const s = "hello"
    }
}
"#;
    let hover = simulate_hover(source, "s");
    assert!(
        hover.as_ref().is_some_and(|h| h == "const s: \"hello\""),
        "const s inside nested fn should show its literal type, got: {:?}",
        hover
    );
}

#[test]
fn hover_nested_const_with_type_annotation() {
    // const with type annotation should show type even when nested
    let source = r#"
fn outer() {
    fn inner() {
        const s: Option<number> = None
    }
}
"#;
    let hover = simulate_hover(source, "s");
    assert!(
        hover.as_ref().is_some_and(|h| h.contains("Option<number>")),
        "let s with type annotation should show type, got: {:?}",
        hover
    );
}

// ── Match arm variant completion tests (#143) ──────────────

#[test]
fn match_context_detects_variants() {
    // Build the index from valid source with the type declaration
    let valid_source = "enum Color { Red, Green, Blue, }";
    let (index, _) = build_index_and_types(valid_source);

    // Simulate incomplete source as it would appear in the editor
    let editor_source = "enum Color { Red, Green, Blue, }\nmatch Color {\n    ";
    let offset = editor_source.len();
    let variants = detect_match_context(editor_source, offset, &index);
    assert!(variants.is_some(), "should detect match context");
    let names: Vec<_> = variants.unwrap().into_iter().map(|(n, _)| n).collect();
    assert!(names.contains(&"Red".to_string()));
    assert!(names.contains(&"Green".to_string()));
    assert!(names.contains(&"Blue".to_string()));
}

#[test]
fn match_context_not_detected_outside_match() {
    let valid_source = "enum Color { Red, Green, Blue, }";
    let (index, _) = build_index_and_types(valid_source);

    let editor_source = "enum Color { Red, Green, Blue, }\nconst x = ";
    let offset = editor_source.len();
    let variants = detect_match_context(editor_source, offset, &index);
    assert!(
        variants.is_none(),
        "should not detect match context outside match block"
    );
}

#[test]
fn match_context_emits_shape_aware_snippets() {
    let source = r#"
enum Shape { Unit,
    Circle(number),
    Rect(number, number),
    Rectangle { width: number, height: number }, }
"#;
    let (index, _) = build_index_and_types(source);
    let editor_source = format!("{source}match Shape {{\n    ");
    let offset = editor_source.len();
    let variants: Vec<_> = detect_match_context(&editor_source, offset, &index)
        .expect("match context")
        .into_iter()
        .collect();

    let by_name = |name: &str| {
        let (n, shape) = variants.iter().find(|(n, _)| n == name).expect(name);
        match_arm_snippet(n, shape.as_ref())
    };

    assert_eq!(by_name("Unit"), "Unit -> $0,");
    assert_eq!(by_name("Circle"), "Circle($1) -> $0,");
    assert_eq!(by_name("Rect"), "Rect($1, $2) -> $0,");
    assert_eq!(
        by_name("Rectangle"),
        "Rectangle { width: $1, height: $2 } -> $0,"
    );
}

// ── JSX attribute completion tests (#144) ──────────────────

#[test]
fn jsx_tag_detected() {
    assert!(is_in_jsx_tag("<button on", 10));
    assert!(is_in_jsx_tag("<div className", 14));
    assert!(!is_in_jsx_tag("<button>content", 15));
    assert!(!is_in_jsx_tag("const x = 42", 10));
}

#[test]
fn jsx_attribute_completions_with_prefix() {
    let items = jsx_attribute_completions("on");
    assert!(!items.is_empty());
    assert!(items.iter().any(|i| i.label == "onClick"));
    assert!(items.iter().any(|i| i.label == "onChange"));
    assert!(
        items.iter().all(|i| i.label.starts_with("on")),
        "all items should start with 'on'"
    );
}

#[test]
fn jsx_attribute_completions_all() {
    let items = jsx_attribute_completions("");
    assert!(items.iter().any(|i| i.label == "className"));
    assert!(items.iter().any(|i| i.label == "onClick"));
    assert!(items.iter().any(|i| i.label == "disabled"));
}

// ── Lambda event completion tests (#145) ───────────────────

#[test]
fn lambda_event_completions_on_change() {
    let source = r#"<input onChange={(e) => e.}"#;
    let offset = source.len();
    let items = lambda_event_completions(source, offset, "");
    assert!(items.is_some(), "should provide event completions");
    let items = items.unwrap();
    assert!(items.iter().any(|i| i.label == "target"));
    assert!(items.iter().any(|i| i.label == "preventDefault()"));
}

#[test]
fn lambda_event_completions_target_value() {
    let source = r#"<input onChange={(e) => e.target.}"#;
    let offset = source.len();
    let items = lambda_event_completions(source, offset, "");
    assert!(
        items.is_some(),
        "should provide target property completions"
    );
    let items = items.unwrap();
    assert!(items.iter().any(|i| i.label == "value"));
    assert!(items.iter().any(|i| i.label == "checked"));
}

#[test]
fn lambda_event_completions_not_in_normal_lambda() {
    let source = r#"fn f(x) = x."#;
    let offset = source.len();
    let items = lambda_event_completions(source, offset, "");
    assert!(
        items.is_none(),
        "should not provide event completions in normal lambda"
    );
}

// ── Unresolved import diagnostic test (#142, #1465) ────────

#[test]
fn an_unresolved_npm_import_is_the_checkers_diagnostic() {
    let dir = tempfile::tempdir().unwrap();
    let (errors, _) = enrich(
        r#"import { nonexistent } from "fake-package-12345""#,
        dir.path(),
    );
    assert_eq!(
        errors
            .iter()
            .filter(|d| d.code.as_deref() == Some("E013"))
            .count(),
        1,
        "{errors:?}"
    );
}

// ── npm `exports` resolution tests (#1433) ─────────────────

/// Write a package into a synthetic `node_modules` tree under `root`.
fn install_package(root: &std::path::Path, name: &str, manifest: &str, files: &[(&str, &str)]) {
    let pkg_dir = root.join("node_modules").join(name);
    std::fs::create_dir_all(&pkg_dir).expect("create package directory");
    std::fs::write(pkg_dir.join("package.json"), manifest).expect("write manifest");
    for (relative, content) in files {
        let path = pkg_dir.join(relative);
        std::fs::create_dir_all(path.parent().expect("file has a parent")).expect("create dir");
        std::fs::write(path, content).expect("write file");
    }
}

/// Run the language server's import enrichment over a source string, against
/// a project directory that holds a synthetic `node_modules` tree.
fn enrich(
    source: &str,
    project_dir: &std::path::Path,
) -> (Vec<tangi_diag::Diagnostic>, SymbolIndex) {
    let program = Parser::new(source).parse_program().unwrap();
    let (pass, foreign) = PackageCompiler::new(project_dir.into()).analyse_editor(
        &project_dir.join("main.tg"),
        source,
        program,
        |_| None,
    );
    let analysed = pass.analysed;
    let mut index = SymbolIndex::build(
        &analysed.program,
        &analysed.name_types,
        &analysed.name_type_map,
    );
    super::resolution::enrich_from_imports(&mut index, &foreign);
    (
        analysed
            .diagnostics
            .into_iter()
            .filter(|d| d.severity == Severity::Error)
            .collect(),
        index,
    )
}

#[test]
fn imported_private_record_intersection_reports_missing_member_at_argument() {
    let dir = tempfile::tempdir().unwrap();
    install_package(
        dir.path(),
        "intersection-sdk",
        r#"{"name":"intersection-sdk","types":"index.d.ts"}"#,
        &[(
            "index.d.ts",
            "type Label = { label: string };\n\
             type Count = { count: number };\n\
             export type Combined = Label & Count;\n\
             export declare function combined(value: Combined): Combined;\n",
        )],
    );
    let valid = "import { combined } from \"intersection-sdk\"\n\
                 combined({ label: \"packed\", count: 42 })\n";
    let (diagnostics, _) = enrich(valid, dir.path());
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let argument = "{ label: \"missing count\" }";
    let source = format!(
        "import {{ combined }} from \"intersection-sdk\"\ncombined({argument})\n"
    );
    let (diagnostics, _) = enrich(&source, dir.path());
    let start = source.find(argument).unwrap();
    assert!(
        diagnostics.iter().any(|diagnostic| {
            diagnostic.code.as_deref() == Some("E001")
                && diagnostic.message.contains("count")
                && diagnostic.span.start == start
                && diagnostic.span.end == start + argument.len()
        }),
        "{diagnostics:?}"
    );
}

/// Issue #1433: `exports` names a `.js` file and declares no `types`
/// condition, so the language server used to report E013.
#[test]
fn exports_without_a_types_condition_reports_no_diagnostic() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path();
    install_package(
        root,
        "zoned",
        r#"{ "name": "zoned", "exports": { ".": { "import": "./dist/esm/index.js" } } }"#,
        &[
            ("dist/esm/index.js", "export function toZonedTime() {}"),
            (
                "dist/esm/index.d.ts",
                "export declare function toZonedTime(date: string, tz: string): string;\n",
            ),
        ],
    );

    let (diags, index) = enrich(
        r#"import { toZonedTime } from "zoned"
export fn show(): string { toZonedTime("today", "UTC") }"#,
        root,
    );

    assert!(
        diags.is_empty(),
        "should resolve without a diagnostic, got: {:?}",
        diags.iter().map(|d| &d.message).collect::<Vec<_>>()
    );
    let symbol = index
        .symbols
        .iter()
        .find(|s| s.name == "toZonedTime")
        .expect("import symbol should exist");
    assert!(
        symbol.detail.contains("->"),
        "hover detail should carry a real function type, got: {}",
        symbol.detail
    );
}

/// A package that ships only JavaScript is installed, so it is not E013.
///
/// The import is still not silent: the checker types the symbol `Foreign`
/// and warns W004 on every call, on both paths. E013 now means one thing
/// only, which is that the package is absent from `node_modules` (#1465).
#[test]
fn a_package_without_any_declaration_file_is_not_e013() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path();
    install_package(
        root,
        "jsonly",
        r#"{ "name": "jsonly", "exports": { ".": { "import": "./dist/index.js" } } }"#,
        &[("dist/index.js", "export const value = 1;\n")],
    );

    let (diags, _) = enrich(
        r#"import { value } from "jsonly"
const _copy = value"#,
        root,
    );
    assert!(
        diags.is_empty(),
        "an installed package must not report E013, got: {:?}",
        diags.iter().map(|d| &d.message).collect::<Vec<_>>()
    );

    let program = Parser::new(r#"import { value } from "jsonly""#)
        .parse_program()
        .unwrap();
    let missing = tangi_core::interop::packages::find_missing_packages(
        &program,
        &HashMap::new(),
        &tangi_core::resolve::TsconfigPaths::default(),
        root,
        root,
    );
    assert!(
        missing.is_empty(),
        "the package is installed, so nothing is missing, got: {missing:?}"
    );
}

/// A workspace hoists `node_modules` above the package that imports from it,
/// so the language server walks up from the project directory to find it.
#[test]
fn a_hoisted_node_modules_resolves_from_a_nested_project_directory() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path();
    install_package(
        root,
        "hoisted",
        r#"{ "name": "hoisted", "exports": { ".": { "import": "./dist/index.js" } } }"#,
        &[
            ("dist/index.js", "export function shout() {}"),
            (
                "dist/index.d.ts",
                "export declare function shout(text: string): string;\n",
            ),
        ],
    );
    let nested = root.join("packages").join("app");
    std::fs::create_dir_all(&nested).expect("create the nested project directory");

    let (diags, index) = enrich(
        r#"import { shout } from "hoisted"
export fn run(): string { shout("hello") }"#,
        &nested,
    );

    assert!(
        diags.is_empty(),
        "the walk-up should reach the parent node_modules, got: {:?}",
        diags.iter().map(|d| &d.message).collect::<Vec<_>>()
    );
    let symbol = index
        .symbols
        .iter()
        .find(|s| s.name == "shout")
        .expect("import symbol should exist");
    assert!(
        symbol.detail.contains("->"),
        "hover detail should carry a real function type, got: {}",
        symbol.detail
    );
}

// ── Import path go-to-definition tests (#196) ──────────────

#[test]
fn import_path_at_offset_on_path_string() {
    let source = r#"import { Todo } from "../types""#;
    // Cursor on the 't' in "../types"
    let quote_pos = source.find('"').unwrap();
    let result = import_path_at_offset(source, quote_pos + 3);
    assert_eq!(result, Some("../types".to_string()));
}

#[test]
fn import_path_at_offset_on_opening_quote() {
    let source = r#"import { Todo } from "../types""#;
    let quote_pos = source.find('"').unwrap();
    let result = import_path_at_offset(source, quote_pos);
    assert_eq!(result, Some("../types".to_string()));
}

#[test]
fn import_path_at_offset_on_closing_quote() {
    let source = r#"import { Todo } from "../types""#;
    // Find the closing quote position
    let first_quote = source.find('"').unwrap();
    let closing_quote = source[first_quote + 1..].find('"').unwrap() + first_quote + 1;
    let result = import_path_at_offset(source, closing_quote);
    assert_eq!(result, Some("../types".to_string()));
}

#[test]
fn import_path_at_offset_not_on_path() {
    let source = r#"import { Todo } from "../types""#;
    // Cursor on "Todo" — not on the path string
    let todo_pos = source.find("Todo").unwrap();
    let result = import_path_at_offset(source, todo_pos);
    assert_eq!(result, None);
}

#[test]
fn import_path_at_offset_non_import_line() {
    let source = r#"const x = "hello""#;
    let result = import_path_at_offset(source, 12);
    assert_eq!(result, None);
}

#[test]
fn import_path_at_offset_multiline() {
    let source = "let x = 42\nimport { Foo } from \"./foo\"\nconst y = 10";
    // Cursor on the path in line 2
    let import_line_start = source.find("import").unwrap();
    let quote_pos = source[import_line_start..].find('"').unwrap() + import_line_start;
    let result = import_path_at_offset(source, quote_pos + 2);
    assert_eq!(result, Some("./foo".to_string()));
}

#[test]
fn import_path_at_offset_single_quotes() {
    let source = "import { Foo } from './foo'";
    let quote_pos = source.find('\'').unwrap();
    let result = import_path_at_offset(source, quote_pos + 2);
    assert_eq!(result, Some("./foo".to_string()));
}

#[test]
fn symbol_index_for_block_function_detail() {
    let source = r#"
struct Todo { text: string, done: boolean }
impl Array<Todo> {
    export fn remaining(self): number { 0 }
}
"#;
    let index = build_index(source);
    let syms = index.find_by_name("remaining");
    assert!(!syms.is_empty());
    assert_eq!(
        syms[0].detail, "export fn remaining(self: Array<Todo>): number",
        "for-block function should show clean signature, not wrapped in for {{ }}"
    );
}

#[test]
fn import_path_at_offset_bare_import() {
    // `import "../todo"` has no `from` keyword
    let source = r#"import "../todo""#;
    let quote_pos = source.find('"').unwrap();
    let result = import_path_at_offset(source, quote_pos + 2);
    assert_eq!(result, Some("../todo".to_string()));
}

#[test]
fn hover_inner_function_shows_unit_return() {
    let source = r#"
export fn outer(): () {
    fn handleAdd(): () {
        Console.log("hi")
    }
    handleAdd()
}
"#;
    let hover = simulate_hover(source, "handleAdd");
    assert!(hover.is_some(), "handleAdd should be found");
    let detail = hover.unwrap();
    eprintln!("HOVER handleAdd: {detail}");
    assert!(
        detail.contains(": ()"),
        "handleAdd hover should show : (), got: {detail}"
    );
}

// ── Go-to-definition simulation tests (#353) ─────────────

/// Simulate go-to-definition: given source + cursor offset,
/// find the word under cursor, look it up in the index, and
/// return the definition's (start, end) if found.
fn simulate_goto_def(source: &str, cursor_offset: usize) -> Option<(usize, usize)> {
    let index = build_index(source);
    let word = word_at_offset(source, cursor_offset);
    eprintln!("GOTO_DEF: cursor_offset={cursor_offset}, word={word:?}");
    if word.is_empty() {
        return None;
    }
    let syms = index.find_by_name(word);
    eprintln!("GOTO_DEF: found {} symbols for {word:?}", syms.len());
    for sym in &syms {
        eprintln!(
            "  sym: name={:?}, kind={:?}, start={}, end={}, import_source={:?}",
            sym.name, sym.kind, sym.start, sym.end, sym.import_source
        );
    }
    for sym in syms {
        if sym.import_source.is_some() {
            continue;
        }
        if cursor_offset >= sym.start && cursor_offset <= sym.end {
            eprintln!("  SKIP (cursor inside span)");
            continue;
        }
        eprintln!("  FOUND definition at {}..{}", sym.start, sym.end);
        return Some((sym.start, sym.end));
    }
    None
}

#[test]
fn goto_def_type_usage_in_annotation() {
    let source = "enum Color { Red, Green, Blue, }\nfn pick(c: Color): string { \"ok\" }\n";
    // Find "Color" in let pick(c: Color)
    let usage_offset = source.find("fn pick(c: Color)").unwrap() + "fn pick(c: ".len();
    eprintln!(
        "Color usage at offset {usage_offset}, char: {:?}",
        &source[usage_offset..usage_offset + 5]
    );
    let result = simulate_goto_def(source, usage_offset);
    assert!(
        result.is_some(),
        "go-to-def on type usage should find definition"
    );
}

#[test]
fn goto_def_const_variable_usage() {
    let source = "fn first(x: number): number { x + 1 }\nfn second(x: number): number { x + 2 }\n\nconst a = first(1)\nconst b = second(a)\n";
    // Find "a" in second(a)
    let usage_offset = source.find("second(a)").unwrap() + "second(".len();
    eprintln!(
        "let a usage at offset {usage_offset}, char: {:?}",
        &source[usage_offset..usage_offset + 1]
    );
    let result = simulate_goto_def(source, usage_offset);
    assert!(
        result.is_some(),
        "go-to-def on let usage should find definition"
    );
}

#[test]
fn goto_def_union_variant_in_match() {
    let source = "enum Color { Red, Green, Blue, }\nfn describe(c: Color): string {\n    match c {\n        Red -> \"red\",\n        Green -> \"green\",\n        Blue -> \"blue\",\n    }\n}\n";
    // Find "Red" in match arm
    let usage_offset = source.find("Red -> \"red\"").unwrap();
    eprintln!(
        "Red usage at offset {usage_offset}, char: {:?}",
        &source[usage_offset..usage_offset + 3]
    );
    let result = simulate_goto_def(source, usage_offset);
    assert!(
        result.is_some(),
        "go-to-def on union variant in match arm should find definition"
    );
}

#[test]
fn type_map_has_field_entries_for_records() {
    let source = r#"
struct User { name: string, age: number }
const u = User(name: "a", age: 1)
"#;
    let (_, type_map) = build_index_and_types(source);
    assert_eq!(
        type_map.get("__field_User_name").map(String::as_str),
        Some("string"),
        "type_map should have __field_User_name"
    );
    assert_eq!(
        type_map.get("__field_User_age").map(String::as_str),
        Some("number"),
        "type_map should have __field_User_age"
    );
    assert_eq!(
        type_map.get("u").map(String::as_str),
        Some("User"),
        "type_map should have u -> User"
    );
}

#[test]
fn dot_access_completions_for_record_type() {
    let source = r#"
struct User { name: string, age: number }
const u = User(name: "a", age: 1)
"#;
    let (index, type_map) = build_index_and_types(source);
    let items = dot_access_completions("u", "", &type_map, &index, |_| None);
    let labels: Vec<&str> = items.iter().map(|i| i.label.as_str()).collect();
    assert!(
        labels.contains(&"name"),
        "should suggest 'name', got: {labels:?}"
    );
    assert!(
        labels.contains(&"age"),
        "should suggest 'age', got: {labels:?}"
    );
}

#[test]
fn dot_access_completions_for_imported_generic_type() {
    // Regression for #1302. When a parameter is typed as an imported
    // generic (e.g. `c: Context<{ Bindings: B }>` from Hono), typing `c.`
    // should suggest Context's declared fields. Previously typing nothing
    // came back because `Context<...>` isn't a Tangi record and none of
    // Strategies 1–3 could enumerate its shape.
    use tangi_core::interop::{ObjectField, TsType};

    // Simulate an imported `Context` with the Hono-shaped fields.
    let context = TsType::Object(vec![
        ObjectField {
            name: "env".to_string(),
            ty: TsType::Any,
            optional: false,
        },
        ObjectField {
            name: "req".to_string(),
            ty: TsType::Any,
            optional: false,
        },
        ObjectField {
            name: "json".to_string(),
            ty: TsType::Function {
                params: vec![],
                return_type: Box::new(TsType::Any),
            },
            optional: false,
        },
    ]);

    let mut type_map = HashMap::new();
    type_map.insert(
        "c".to_string(),
        "Context<{ Bindings: Bindings }>".to_string(),
    );
    let index = SymbolIndex::default();

    let items = dot_access_completions("c", "", &type_map, &index, |name| {
        (name == "Context").then_some(&context)
    });
    let labels: Vec<&str> = items.iter().map(|i| i.label.as_str()).collect();
    assert!(
        labels.contains(&"env"),
        "should suggest 'env', got: {labels:?}"
    );
    assert!(
        labels.contains(&"req"),
        "should suggest 'req', got: {labels:?}"
    );
    assert!(
        labels.contains(&"json"),
        "should suggest 'json', got: {labels:?}"
    );
    // Function fields render as METHOD, plain fields as PROPERTY.
    let json_item = items.iter().find(|i| i.label == "json").unwrap();
    assert_eq!(json_item.kind, Some(CompletionItemKind::METHOD));
}

// ── Formatting range helper ──────────────────────────────────────

#[test]
fn end_position_no_trailing_newline() {
    let pos = end_position("const x = 1");
    assert_eq!(pos, Position::new(0, 11));
}

#[test]
fn end_position_single_trailing_newline() {
    let pos = end_position("const x = 1\n");
    assert_eq!(pos, Position::new(1, 0));
}

#[test]
fn end_position_multiple_trailing_newlines_covers_all() {
    // The previous implementation using `str::lines()` returned (2, 0) here,
    // leaving the final "\n" outside the edit range — which caused the
    // formatter to leave two trailing newlines after applying the TextEdit.
    let pos = end_position("const x = 1\n\n\n");
    assert_eq!(pos, Position::new(3, 0));
}

#[test]
fn end_position_multiline_no_trailing_newline() {
    let pos = end_position("let a = 1\nconst b = 2");
    assert_eq!(pos, Position::new(1, 11));
}

#[test]
fn end_position_utf16_surrogate_pair_on_last_line() {
    // "𝕊" (U+1D54A) is encoded as two UTF-16 code units — LSP character
    // offsets must count code units, not chars.
    let pos = end_position("const s = \"𝕊\"");
    assert_eq!(pos, Position::new(0, 14));
}

#[test]
fn fluent_method_hover_uses_the_instantiated_receiver() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("sdk.ts"),
        r#"
        interface Decoder<T> { min(n: number | { limit: number; metadata: unknown }): Decoder<T>; parse(input: unknown): T }
        export declare function decoder<T>(example: T): Decoder<T>;
    "#,
    )
    .unwrap();
    let source = r#"import { decoder } from "./sdk"
export fn read(input: string): string {
    const schema = decoder("example").min(2)
    schema.parse(input)
}"#;
    let compiler = PackageCompiler::new(dir.path().to_owned());
    let module = compiler
        .analyse_parsed(
            &dir.path().join("main.tg"),
            source,
            Parser::new(source).parse_program().unwrap(),
            |_| None,
        )
        .analysed;
    assert!(module.diagnostics.is_empty(), "{:?}", module.diagnostics);
    let (_, ty) =
        find_enclosing_call_method_sig(&module.program, source.find("parse(").unwrap(), "parse")
            .unwrap();
    assert_eq!(ty, Type::String);
}

// ── Ambient cache fingerprint (#1431) ───────────────────────────

/// Build a project dir with a tsconfig and an empty `node_modules`.
fn ambient_project() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(
        dir.path().join("tsconfig.json"),
        r#"{"compilerOptions": {"lib": ["es5"]}}"#,
    )
    .expect("write tsconfig");
    std::fs::create_dir(dir.path().join("node_modules")).expect("create node_modules");

    dir
}

#[test]
fn fingerprint_moves_when_tsconfig_content_changes() {
    let dir = ambient_project();
    let before = AmbientFingerprint::read(dir.path());
    std::fs::write(
        dir.path().join("tsconfig.json"),
        r#"{"compilerOptions": {"lib": ["es6"]}}"#,
    )
    .expect("rewrite tsconfig");

    // The rewrite keeps the byte count, so a length check alone misses it.
    assert_ne!(before, AmbientFingerprint::read(dir.path()));
}

#[test]
fn inherited_ambient_changes_invalidate_live_projects() {
    let dir = ambient_project();
    std::fs::write(
        dir.path().join("tsconfig.json"),
        r#"{"extends":"./base.json"}"#,
    )
    .unwrap();
    let base = dir.path().join("base.json");
    std::fs::write(&base, r#"{"compilerOptions":{"lib":["es5"]}}"#).unwrap();
    let before = AmbientFingerprint::read(dir.path());
    std::fs::write(base, r#"{"compilerOptions":{"lib":["dom"]}}"#).unwrap();
    assert_ne!(before, AmbientFingerprint::read(dir.path()));
}

#[test]
fn fingerprint_holds_still_when_nothing_changes() {
    let dir = ambient_project();

    assert_eq!(
        AmbientFingerprint::read(dir.path()),
        AmbientFingerprint::read(dir.path())
    );
}

#[test]
fn workspace_bun_lock_change_invalidates_nested_ambient_cache() {
    let dir = ambient_project();
    let package = dir.path().join("packages/app");
    std::fs::create_dir_all(&package).expect("create workspace package");
    let lock = dir.path().join("bun.lock");
    std::fs::write(&lock, "{}").expect("write lockfile");
    let before = AmbientFingerprint::read(&package);
    std::fs::write(&lock, r#"{"packages": {}}"#).expect("update lockfile");
    assert_ne!(before, AmbientFingerprint::read(&package));
}

#[test]
fn install_stamp_prefers_the_npm_lockfile() {
    let dir = ambient_project();
    let lockfile = dir.path().join("node_modules/.package-lock.json");
    std::fs::write(&lockfile, "{}").expect("write lockfile");
    let before = InstallStamp::read(dir.path());
    assert_eq!(before.path, Some(lockfile.clone()));

    std::fs::write(&lockfile, r#"{"packages": {}}"#).expect("rewrite lockfile");

    assert_ne!(before, InstallStamp::read(dir.path()));
}

#[test]
fn install_stamp_falls_back_to_the_pnpm_manifest() {
    let dir = ambient_project();
    let manifest = dir.path().join("node_modules/.modules.yaml");
    std::fs::write(&manifest, "hoistPattern:\n").expect("write manifest");

    assert_eq!(InstallStamp::read(dir.path()).path, Some(manifest));
}

#[test]
fn install_stamp_falls_back_to_the_types_dir() {
    let dir = ambient_project();
    let types = dir.path().join("node_modules/@types");
    std::fs::create_dir(&types).expect("create @types");

    assert_eq!(InstallStamp::read(dir.path()).path, Some(types));
}

#[test]
fn install_stamp_falls_back_to_node_modules() {
    let dir = ambient_project();

    assert_eq!(
        InstallStamp::read(dir.path()).path,
        Some(dir.path().join("node_modules"))
    );
}

#[test]
fn install_stamp_is_empty_without_node_modules() {
    let dir = tempfile::tempdir().expect("tempdir");

    assert_eq!(InstallStamp::read(dir.path()), InstallStamp::default());
}

#[test]
fn fingerprint_moves_when_node_modules_disappears() {
    let dir = ambient_project();
    let before = AmbientFingerprint::read(dir.path());
    std::fs::remove_dir_all(dir.path().join("node_modules")).expect("remove node_modules");

    assert_ne!(before, AmbientFingerprint::read(dir.path()));
}

// Keep the real client transport running: publication assertions below inspect
// actual JSON-RPC notifications, rather than only the cached document.
async fn scheduling_server() -> (
    Arc<TangiLsp>,
    tokio::io::BufReader<tokio::io::DuplexStream>,
    tokio::task::JoinHandle<()>,
) {
    let mut client = None;
    let (service, socket) = LspService::new(|value| {
        client = Some(value.clone());
        TangiLsp::new(value)
    });
    let (wire, reader) = tokio::io::duplex(64 * 1024);
    let (input, output) = tokio::io::split(wire);
    let transport = tokio::spawn(async move {
        Server::new(input, output, socket).serve(service).await;
    });
    let mut reader = tokio::io::BufReader::new(reader);
    scheduling_send(
        &mut reader,
        serde_json::json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": { "capabilities": {} }
        }),
    )
    .await;
    assert_eq!(scheduling_message(&mut reader).await["id"], 1);
    scheduling_send(
        &mut reader,
        serde_json::json!({
            "jsonrpc": "2.0", "method": "initialized", "params": {}
        }),
    )
    .await;
    // The initialized handler logs after the protocol state transitions.
    while scheduling_message(&mut reader).await["method"] != "window/logMessage" {}
    (Arc::new(TangiLsp::new(client.unwrap())), reader, transport)
}

async fn scheduling_message(
    wire: &mut tokio::io::BufReader<tokio::io::DuplexStream>,
) -> serde_json::Value {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt};
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        let mut length = 0;
        loop {
            let mut line = String::new();
            assert_ne!(wire.read_line(&mut line).await.unwrap(), 0);
            if line == "\r\n" {
                break;
            }
            if let Some(value) = line.strip_prefix("Content-Length: ") {
                length = value.trim().parse::<usize>().unwrap();
            }
        }
        let mut body = vec![0; length];
        wire.read_exact(&mut body).await.unwrap();
        serde_json::from_slice(&body).unwrap()
    })
    .await
    .unwrap()
}

async fn scheduling_send(
    wire: &mut tokio::io::BufReader<tokio::io::DuplexStream>,
    message: serde_json::Value,
) {
    use tokio::io::AsyncWriteExt;
    let body = message.to_string();
    wire.get_mut()
        .write_all(format!("Content-Length: {}\r\n\r\n{}", body.len(), body).as_bytes())
        .await
        .unwrap();
}

async fn scheduling_diagnostic(
    wire: &mut tokio::io::BufReader<tokio::io::DuplexStream>,
) -> serde_json::Value {
    loop {
        let message = scheduling_message(wire).await;
        if message["method"] == "textDocument/publishDiagnostics" {
            return message["params"].clone();
        }
    }
}

async fn scheduling_accepted(server: &TangiLsp, uri: &Url, version: i32) {
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            if server
                .inputs
                .lock()
                .await
                .open
                .get(uri)
                .is_some_and(|input| input.version == version)
            {
                return;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
}

async fn scheduling_pause(
    project: &Project,
) -> (
    tokio::sync::oneshot::Receiver<()>,
    tokio::sync::oneshot::Sender<()>,
) {
    let (reached, waiting) = tokio::sync::oneshot::channel();
    let (resume, paused) = tokio::sync::oneshot::channel();
    *project.before_commit.lock().await = Some((reached, paused));
    (waiting, resume)
}

fn scheduling_project() -> (tempfile::TempDir, Url) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("package.json"), "{}").unwrap();
    let uri = Url::from_file_path(dir.path().join("main.tg")).unwrap();
    (dir, uri)
}

fn scheduling_syntax_paths(
    cache: &Option<(AmbientFingerprint, PackageCompiler)>,
) -> HashSet<PathBuf> {
    let mut paths = HashSet::new();
    if let Some((_, compiler)) = cache {
        compiler.retain_editor_syntax(|path| {
            paths.insert(path.to_owned());
            true
        });
    }
    paths
}

#[test]
fn editor_snapshots_release_emission_plans_without_losing_expression_types() {
    let (_dir, uri) = scheduling_project();
    let mut source = String::from("fn identity<T>(value: T): T { value }\n");
    for index in 0..128 {
        source.push_str(&format!("export const value{index} = identity({index})\n"));
    }
    let baseline = analyse::analyse_module(&source, ModuleInputs::default());
    let resolution = &baseline.program.resolution;
    assert_eq!(resolution.calls.len(), 128);
    // This is a conservative retained-payload lower bound, not an allocator or
    // RSS measurement: bucket overhead, signatures and interned names add more.
    let plan_bytes = resolution.calls.len()
        * std::mem::size_of::<(ExprId, tangi_core::hir::ResolvedCall)>()
        + resolution.references.len() * std::mem::size_of::<(ExprId, tangi_core::hir::SymbolId)>();
    let mut cache = None;
    let (document, diagnostics) = TangiLsp::analyse_document(
        &mut cache,
        &HashMap::new(),
        &uri,
        &Arc::from(source.as_str()),
        1,
        || false,
    )
    .unwrap();
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let program = document.typed_program.as_ref().unwrap();
    assert_eq!(*program.resolution, tangi_core::hir::Resolution::default());
    eprintln!("128 generic calls: retained HIR payload lower bound {plan_bytes} -> 0 bytes");
    let offset = source.rfind("identity(127)").unwrap() + "identity(".len();
    assert_eq!(
        find_expr_type_at_offset(program, offset).unwrap().1,
        find_expr_type_at_offset(&baseline.program, offset)
            .unwrap()
            .1
    );
    assert_eq!(
        document
            .references
            .definition_at_offset(offset - "identity(".len()),
        baseline
            .references
            .definition_at_offset(offset - "identity(".len())
    );
}

async fn assert_snapshot_editor_answers(server: &TangiLsp, uri: &Url, source: &str) {
    use tower_lsp::LanguageServer;

    let position = |offset| offset_to_position(source, offset);
    let hover = server
        .hover(
            serde_json::from_value(serde_json::json!({
                "textDocument": {"uri": uri},
                "position": position(source.rfind("answer)").unwrap())
            }))
            .unwrap(),
        )
        .await
        .unwrap()
        .unwrap();
    assert!(serde_json::to_string(&hover).unwrap().contains("number"));
    let definition = server
        .goto_definition(
            serde_json::from_value(serde_json::json!({
                "textDocument": {"uri": uri},
                "position": position(source.find("identity(read").unwrap())
            }))
            .unwrap(),
        )
        .await
        .unwrap()
        .unwrap();
    let tower_lsp::lsp_types::GotoDefinitionResponse::Scalar(definition) = definition else {
        panic!("expected local definition");
    };
    assert_eq!(&definition.uri, uri);
    assert_eq!(definition.range.start.line, 2);
    let renamed = server
        .rename(
            serde_json::from_value(serde_json::json!({
                "textDocument": {"uri": uri},
                "position": position(source.find("identity(read").unwrap()),
                "newName": "keep"
            }))
            .unwrap(),
        )
        .await
        .unwrap()
        .unwrap();
    let edits = &renamed.changes.as_ref().unwrap()[uri];
    assert_eq!(edits.len(), 2);
    assert!(edits.iter().all(|edit| edit.new_text == "keep"));
    let signatures = server
        .signature_help(
            serde_json::from_value(serde_json::json!({
                "textDocument": {"uri": uri},
                "position": position(source.rfind("echo(answer").unwrap() + 5)
            }))
            .unwrap(),
        )
        .await
        .unwrap()
        .unwrap();
    assert!(signatures.signatures[0].label.contains("number"));
    let completion = server
        .completion(
            serde_json::from_value(serde_json::json!({
                "textDocument": {"uri": uri},
                "position": position(source.rfind("answer)").unwrap() + 3)
            }))
            .unwrap(),
        )
        .await
        .unwrap()
        .unwrap();
    let tower_lsp::lsp_types::CompletionResponse::Array(items) = completion else {
        panic!("expected symbol completions");
    };
    assert!(items.iter().any(|item| item.label == "answer"));
}

#[tokio::test]
async fn scheduling_compact_snapshots_preserve_editor_answers_across_dependency_changes() {
    use tower_lsp::LanguageServer;

    let (server, mut wire, transport) = scheduling_server().await;
    let (dir, uri) = scheduling_project();
    let dependency = dir.path().join("dep.tg");
    let foreign = dir.path().join("foreign.ts");
    std::fs::write(
        &foreign,
        "export function echo(value: number): number { return value; }",
    )
    .unwrap();
    let source = concat!(
        "import { read } from \"./dep\"\n",
        "import { echo } from \"./foreign\"\n",
        "fn identity<T>(value: T): T { value }\n",
        "export const answer: number = identity(read())\n",
        "export const echoed = echo(answer)\n",
    );
    let mut previous_plan = None::<std::sync::Weak<tangi_core::hir::Resolution>>;
    for version in 1..=16 {
        std::fs::write(
            &dependency,
            if version % 2 == 0 {
                "export fn read(): string { \"changed\" }"
            } else {
                "export fn read(): number { 42 }"
            },
        )
        .unwrap();
        if version == 1 {
            server.edit_document(uri.clone(), source, 1, true).await;
        } else {
            server
                .did_change_watched_files(
                    serde_json::from_value(serde_json::json!({
                        "changes": [{
                            "uri": Url::from_file_path(&dependency).unwrap(),
                            "type": 2
                        }]
                    }))
                    .unwrap(),
                )
                .await;
        }
        let publication = scheduling_diagnostic(&mut wire).await;
        assert_eq!(publication["version"], 1);
        assert_eq!(
            publication["diagnostics"].as_array().unwrap().is_empty(),
            version % 2 != 0,
            "{publication}"
        );
        {
            let documents = server.documents.read().await;
            let program = documents[&uri].typed_program.as_ref().unwrap();
            assert_eq!(*program.resolution, tangi_core::hir::Resolution::default());
            if let Some(previous) = previous_plan.take() {
                assert!(previous.upgrade().is_none(), "retired snapshot retained");
            }
            previous_plan = Some(Arc::downgrade(&program.resolution));
        }
        assert_snapshot_editor_answers(&server, &uri, source).await;
    }
    server.forget_document(&uri).await;
    assert!(scheduling_diagnostic(&mut wire).await["version"].is_null());
    assert!(previous_plan.unwrap().upgrade().is_none());
    assert!(server.reverse_deps.read().await.is_empty());
    transport.abort();
}

#[tokio::test]
async fn scheduling_project_discovery_transfers_published_dependency_ownership() {
    for keep_import in [true, false] {
        let (server, mut wire, transport) = scheduling_server().await;
        let (dir, keeper) = scheduling_project();
        let nested = dir.path().join("nested");
        std::fs::create_dir(&nested).unwrap();
        std::fs::write(
            dir.path().join("dep.tg"),
            "export fn value(): number { 42 }",
        )
        .unwrap();
        let uri = Url::from_file_path(nested.join("main.tg")).unwrap();
        let source = "import { value } from \"../dep\"\nconst answer = value()";
        server
            .edit_document(keeper, "const keep_parent = true", 1, true)
            .await;
        scheduling_diagnostic(&mut wire).await;
        server.edit_document(uri.clone(), source, 1, true).await;
        scheduling_diagnostic(&mut wire).await;
        let parent = server.inputs.lock().await.open[&uri].project.clone();
        let dependency = HashSet::from([dir.path().join("dep.tg").canonicalize().unwrap()]);
        assert_eq!(
            scheduling_syntax_paths(&*parent.analysis.lock().await),
            dependency
        );

        std::fs::write(nested.join("tsconfig.json"), "{}").unwrap();
        server
            .edit_document(
                uri.clone(),
                if keep_import {
                    source
                } else {
                    "const detached = true"
                },
                2,
                false,
            )
            .await;
        assert_eq!(scheduling_diagnostic(&mut wire).await["version"], 2);
        let child = server.inputs.lock().await.open[&uri].project.clone();
        assert!(!Arc::ptr_eq(&parent, &child));
        assert!(scheduling_syntax_paths(&*parent.analysis.lock().await).is_empty());
        let retained = scheduling_syntax_paths(&*child.analysis.lock().await);
        if keep_import {
            assert_eq!(retained, dependency);
        } else {
            assert!(retained.is_empty());
        }
        server.forget_document(&uri).await;
        assert!(scheduling_diagnostic(&mut wire).await["version"].is_null());
        assert!(scheduling_syntax_paths(&*child.analysis.lock().await).is_empty());
        transport.abort();
    }
}

#[tokio::test]
async fn scheduling_repeated_project_changes_release_retired_state() {
    let (server, mut wire, transport) = scheduling_server().await;
    let (dir, _) = scheduling_project();
    let nested = dir.path().join("nested");
    std::fs::create_dir(&nested).unwrap();
    let config = nested.join("tsconfig.json");
    let uri = Url::from_file_path(nested.join("main.tg")).unwrap();
    std::fs::write(
        dir.path().join("dep.tg"),
        "export fn value(): number { 42 }",
    )
    .unwrap();
    let source = "import { value } from \"../dep\"\nexport const answer: number = value()";
    let mut retired_project = None::<std::sync::Weak<Project>>;
    let mut retired_source = None::<std::sync::Weak<str>>;
    for version in 1..=64 {
        if version % 2 == 0 {
            std::fs::write(&config, "{}").unwrap();
        } else if config.exists() {
            std::fs::remove_file(&config).unwrap();
        }
        server
            .edit_document(uri.clone(), source, version, version == 1)
            .await;
        let publication = scheduling_diagnostic(&mut wire).await;
        assert_eq!(publication["version"], version);
        assert_eq!(publication["diagnostics"], serde_json::json!([]));
        if let Some(project) = retired_project.take() {
            assert!(project.upgrade().is_none(), "retired project retained");
        }
        if let Some(source) = retired_source.take() {
            assert!(source.upgrade().is_none(), "retired buffer retained");
        }
        let inputs = server.inputs.lock().await;
        assert!(inputs.pending.is_empty());
        assert!(inputs.in_flight.is_empty());
        assert!(Arc::ptr_eq(
            &inputs.open[&uri].source,
            &server.documents.read().await[&uri].content
        ));
        retired_project = Some(Arc::downgrade(&inputs.open[&uri].project));
        retired_source = Some(Arc::downgrade(&inputs.open[&uri].source));
        drop(inputs);
        assert_eq!(server.projects.lock().await.roots.len(), 1);
        assert_eq!(server.documents.read().await.len(), 1);
        assert_eq!(server.reverse_deps.read().await.len(), 1);
    }
    server.forget_document(&uri).await;
    assert!(scheduling_diagnostic(&mut wire).await["version"].is_null());
    assert!(retired_project.unwrap().upgrade().is_none());
    assert!(retired_source.unwrap().upgrade().is_none());
    assert!(server.projects.lock().await.roots.is_empty());
    assert!(server.documents.read().await.is_empty());
    assert!(server.reverse_deps.read().await.is_empty());
    transport.abort();
}

#[tokio::test]
async fn scheduling_repeated_edit_bursts_publish_only_latest_diagnostics() {
    let (server, mut wire, transport) = scheduling_server().await;
    let (_dir, uri) = scheduling_project();
    server
        .edit_document(uri.clone(), "const answer = 0", 0, true)
        .await;
    scheduling_diagnostic(&mut wire).await;
    let project = server.inputs.lock().await.open[&uri].project.clone();
    for round in 0..24 {
        let (reached, resume) = scheduling_pause(&project).await;
        let mut edits = Vec::new();
        let mut sources = Vec::new();
        let spawn_edit = |edit| {
            let server = server.clone();
            let uri = uri.clone();
            tokio::spawn(async move {
                let source = if edit == 8 && round % 2 == 0 {
                    "export const answer: number = \"wrong\""
                } else {
                    "export const answer: number = 42"
                };
                server
                    .edit_document(uri, source, round * 8 + edit, false)
                    .await;
            })
        };
        edits.push(spawn_edit(1));
        reached.await.unwrap();
        sources.push(Arc::downgrade(
            &server.inputs.lock().await.open[&uri].source,
        ));
        for edit in 2..=8 {
            edits.push(spawn_edit(edit));
            scheduling_accepted(&server, &uri, round * 8 + edit).await;
            sources.push(Arc::downgrade(
                &server.inputs.lock().await.open[&uri].source,
            ));
        }
        resume.send(()).unwrap();
        for edit in edits {
            edit.await.unwrap();
        }
        let publication = scheduling_diagnostic(&mut wire).await;
        assert_eq!(publication["version"], (round + 1) * 8);
        assert_eq!(
            publication["diagnostics"].as_array().unwrap().is_empty(),
            round % 2 != 0
        );
        assert!(sources[..7].iter().all(|source| source.upgrade().is_none()));
        let inputs = server.inputs.lock().await;
        assert!(inputs.pending.is_empty());
        assert!(inputs.in_flight.is_empty());
        assert_eq!(inputs.open.len(), 1);
    }
    server.forget_document(&uri).await;
    assert!(scheduling_diagnostic(&mut wire).await["version"].is_null());
    transport.abort();
}

#[tokio::test]
async fn scheduling_repeated_project_visits_release_closed_sessions() {
    let (server, mut wire, transport) = scheduling_server().await;
    for _ in 0..32 {
        let (_dir, uri) = scheduling_project();
        server
            .edit_document(uri.clone(), "export const answer = 42", 1, true)
            .await;
        let publication = scheduling_diagnostic(&mut wire).await;
        assert_eq!(publication["uri"], uri.as_str());
        assert_eq!(publication["version"], 1);
        assert_eq!(publication["diagnostics"], serde_json::json!([]));
        let (project, source) = {
            let inputs = server.inputs.lock().await;
            (
                Arc::downgrade(&inputs.open[&uri].project),
                Arc::downgrade(&inputs.open[&uri].source),
            )
        };
        server.forget_document(&uri).await;
        let publication = scheduling_diagnostic(&mut wire).await;
        assert_eq!(publication["uri"], uri.as_str());
        assert!(publication["version"].is_null());
        assert_eq!(publication["diagnostics"], serde_json::json!([]));
        assert!(project.upgrade().is_none());
        assert!(source.upgrade().is_none());
        assert!(server.projects.lock().await.roots.is_empty());
        assert!(server.documents.read().await.is_empty());
        assert!(server.reverse_deps.read().await.is_empty());
        let inputs = server.inputs.lock().await;
        assert!(inputs.open.is_empty());
        assert!(inputs.pending.is_empty());
        assert!(inputs.in_flight.is_empty());
    }
    transport.abort();
}

#[tokio::test]
async fn scheduling_close_during_project_transfer_releases_published_owner() {
    let (server, mut wire, transport) = scheduling_server().await;
    let (dir, keeper) = scheduling_project();
    let nested = dir.path().join("nested");
    std::fs::create_dir(&nested).unwrap();
    std::fs::write(
        dir.path().join("dep.tg"),
        "export fn value(): number { 42 }",
    )
    .unwrap();
    let uri = Url::from_file_path(nested.join("main.tg")).unwrap();
    let source = "import { value } from \"../dep\"\nconst answer = value()";
    server
        .edit_document(keeper, "const keep_parent = true", 1, true)
        .await;
    scheduling_diagnostic(&mut wire).await;
    server.edit_document(uri.clone(), source, 1, true).await;
    scheduling_diagnostic(&mut wire).await;
    let parent = server.inputs.lock().await.open[&uri].project.clone();
    std::fs::write(nested.join("tsconfig.json"), "{}").unwrap();
    let child_uri = Url::from_file_path(nested.join("keeper.tg")).unwrap();
    server
        .edit_document(child_uri.clone(), "const keep_child = true", 1, true)
        .await;
    scheduling_diagnostic(&mut wire).await;
    let child = server.inputs.lock().await.open[&child_uri].project.clone();
    let (reached, resume) = scheduling_pause(&child).await;
    let editing = {
        let server = server.clone();
        let uri = uri.clone();
        tokio::spawn(async move { server.edit_document(uri, source, 2, false).await })
    };
    reached.await.unwrap();
    server.forget_document(&uri).await;
    assert!(scheduling_diagnostic(&mut wire).await["version"].is_null());
    resume.send(()).unwrap();
    editing.await.unwrap();
    assert!(!server.documents.read().await.contains_key(&uri));
    assert!(scheduling_syntax_paths(&*parent.analysis.lock().await).is_empty());
    assert!(scheduling_syntax_paths(&*child.analysis.lock().await).is_empty());
    transport.abort();
}

#[tokio::test]
async fn scheduling_failed_resolver_retains_only_current_dependency_graph() {
    let (server, mut wire, transport) = scheduling_server().await;
    let (dir, uri) = scheduling_project();
    std::fs::write(
        dir.path().join("tangi.jsonc"),
        r#"{"environments":{"core":{"runtime":"es","types":["missing-editor-types"]}}}"#,
    )
    .unwrap();
    for version in 1..=4 {
        let dependency = dir.path().join(format!("dep{version}.tg"));
        std::fs::write(&dependency, "export fn value(): number { 42 }").unwrap();
        server
            .edit_document(
                uri.clone(),
                format!("import {{ value }} from \"./dep{version}\"\nconst answer = value()"),
                version,
                version == 1,
            )
            .await;
        let diagnostic = scheduling_diagnostic(&mut wire).await;
        assert_eq!(diagnostic["version"], version);
        assert!(
            diagnostic["diagnostics"]
                .as_array()
                .unwrap()
                .iter()
                .any(|d| {
                    d["severity"] == 1
                        && d["message"]
                            .as_str()
                            .unwrap()
                            .contains("missing-editor-types")
                }),
            "{diagnostic}"
        );
        let project = server.inputs.lock().await.open[&uri].project.clone();
        assert_eq!(
            scheduling_syntax_paths(&*project.analysis.lock().await),
            HashSet::from([dependency.canonicalize().unwrap()])
        );
    }
    let project = server.inputs.lock().await.open[&uri].project.clone();
    server
        .edit_document(uri.clone(), "const detached = true", 5, false)
        .await;
    assert_eq!(scheduling_diagnostic(&mut wire).await["version"], 5);
    assert!(scheduling_syntax_paths(&*project.analysis.lock().await).is_empty());
    server.forget_document(&uri).await;
    scheduling_diagnostic(&mut wire).await;
    transport.abort();
}

#[tokio::test]
async fn scheduling_close_prunes_after_compiler_acquisition_before_analysis() {
    let (server, mut wire, transport) = scheduling_server().await;
    let (dir, uri) = scheduling_project();
    let keeper = Url::from_file_path(dir.path().join("keeper.tg")).unwrap();
    std::fs::write(
        dir.path().join("dep.tg"),
        "export fn value(): number { 42 }",
    )
    .unwrap();
    let source = "import { value } from \"./dep\"\nconst answer = value()";
    server.edit_document(uri.clone(), source, 1, true).await;
    scheduling_diagnostic(&mut wire).await;
    server
        .edit_document(keeper, "const keep_project = true", 1, true)
        .await;
    scheduling_diagnostic(&mut wire).await;
    let project = server.inputs.lock().await.open[&uri].project.clone();
    let (reached, waiting) = tokio::sync::oneshot::channel();
    let (resume, paused) = tokio::sync::oneshot::channel();
    *project.after_acquire.lock().await = Some((reached, paused));
    let editing = {
        let server = server.clone();
        let uri = uri.clone();
        tokio::spawn(async move { server.edit_document(uri, source, 2, false).await })
    };
    waiting.await.unwrap();
    server.forget_document(&uri).await;
    let close = scheduling_diagnostic(&mut wire).await;
    assert!(close["version"].is_null());
    resume.send(()).unwrap();
    editing.await.unwrap();
    assert!(!server.documents.read().await.contains_key(&uri));
    assert!(scheduling_syntax_paths(&*project.analysis.lock().await).is_empty());
    assert_eq!(
        project.analyses.load(std::sync::atomic::Ordering::Relaxed),
        2
    );
    transport.abort();
}

#[tokio::test]
async fn scheduling_shared_dependency_cache_lifetime_is_project_local() {
    let (server, mut wire, transport) = scheduling_server().await;
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("shared.tg"),
        "export fn value(): number { 42 }",
    )
    .unwrap();
    let mut uris = Vec::new();
    for name in ["a", "b"] {
        let root = dir.path().join(name);
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("package.json"), "{}").unwrap();
        let uri = Url::from_file_path(root.join("main.tg")).unwrap();
        server
            .edit_document(
                uri.clone(),
                "import { value } from \"../shared\"\nconst answer = value()",
                1,
                true,
            )
            .await;
        let diagnostic = scheduling_diagnostic(&mut wire).await;
        assert!(
            diagnostic["diagnostics"]
                .as_array()
                .unwrap()
                .iter()
                .all(|d| d["severity"] != 1)
        );
        uris.push(uri);
    }
    let a = server.inputs.lock().await.open[&uris[0]].project.clone();
    let b = server.inputs.lock().await.open[&uris[1]].project.clone();
    let shared = HashSet::from([dir.path().join("shared.tg").canonicalize().unwrap()]);
    assert_eq!(scheduling_syntax_paths(&*a.analysis.lock().await), shared);
    assert_eq!(scheduling_syntax_paths(&*b.analysis.lock().await), shared);
    server
        .edit_document(uris[0].clone(), "const detached = true", 2, false)
        .await;
    scheduling_diagnostic(&mut wire).await;
    assert!(scheduling_syntax_paths(&*a.analysis.lock().await).is_empty());
    assert_eq!(scheduling_syntax_paths(&*b.analysis.lock().await), shared);
    server.forget_document(&uris[1]).await;
    scheduling_diagnostic(&mut wire).await;
    assert!(scheduling_syntax_paths(&*a.analysis.lock().await).is_empty());
    assert!(scheduling_syntax_paths(&*b.analysis.lock().await).is_empty());
    transport.abort();
}

#[tokio::test]
async fn scheduling_dependency_churn_releases_graph_bucket_storage() {
    let (server, mut wire, transport) = scheduling_server().await;
    let (dir, uri) = scheduling_project();
    let mut source = String::new();
    for index in 0..96 {
        std::fs::write(
            dir.path().join(format!("dep{index}.tg")),
            format!("export fn value{index}(): number {{ {index} }}"),
        )
        .unwrap();
        source.push_str(&format!("import {{ value{index} }} from \"./dep{index}\"\n"));
    }
    server.edit_document(uri.clone(), source, 1, true).await;
    scheduling_diagnostic(&mut wire).await;
    let project = server.inputs.lock().await.open[&uri].project.clone();
    let before = project.syntax.lock().unwrap().dependencies.capacity();
    let reverse_before = server.reverse_deps.read().await.capacity();
    assert!(before > 64);
    assert!(reverse_before > 64);
    server
        .edit_document(
            uri.clone(),
            "import { value0 } from \"./dep0\"\nconst answer: number = value0()",
            2,
            false,
        )
        .await;
    let diagnostic = scheduling_diagnostic(&mut wire).await;
    assert_eq!(diagnostic["version"], 2);
    assert!(
        diagnostic["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .all(|diagnostic| diagnostic["severity"] != 1),
        "{diagnostic}"
    );
    let live = dir.path().join("dep0.tg").canonicalize().unwrap();
    {
        let syntax = project.syntax.lock().unwrap();
        assert_eq!(syntax.dependencies.len(), 1);
        assert_eq!(syntax.dependencies[&live], 1);
        assert!(syntax.dependencies.capacity() < before);
        eprintln!(
            "96 -> 1 dependencies: liveness buckets {} -> {}",
            before,
            syntax.dependencies.capacity()
        );
    }
    {
        let reverse = server.reverse_deps.read().await;
        assert_eq!(reverse.len(), 1);
        assert!(reverse[&live].contains(&uri));
        assert!(reverse.capacity() < reverse_before);
    }
    assert_eq!(
        scheduling_syntax_paths(&*project.analysis.lock().await),
        HashSet::from([live])
    );
    // Exercise gradual removals too: a high-water allocation must not survive
    // indefinitely merely because each individual edit removes only one edge.
    let mut version = 2;
    for cycle in 1..=2 {
        for count in (1..=96).rev() {
            let mut source = String::new();
            let expected: HashSet<_> = (0..count)
                .map(|index| {
                    source.push_str(&format!(
                        "import {{ value{index} }} from \"./dep{index}\"\n"
                    ));
                    dir.path()
                        .join(format!("dep{index}.tg"))
                        .canonicalize()
                        .unwrap()
                })
                .collect();
            for index in 0..count {
                source.push_str(&format!(
                    "export const answer{index}: number = value{index}()\n"
                ));
            }
            version += 1;
            server
                .edit_document(uri.clone(), source, version, false)
                .await;
            let diagnostic = scheduling_diagnostic(&mut wire).await;
            assert_eq!(diagnostic["version"], version);
            assert!(
                diagnostic["diagnostics"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|diagnostic| diagnostic["severity"] != 1),
                "{diagnostic}"
            );
            let syntax_capacity = {
                let syntax = project.syntax.lock().unwrap();
                assert_eq!(
                    syntax.dependencies.keys().cloned().collect::<HashSet<_>>(),
                    expected
                );
                assert!(syntax.dependencies.values().all(|count| *count == 1));
                assert!(syntax.dependencies.capacity() <= (count * 4).max(64));
                syntax.dependencies.capacity()
            };
            let reverse_capacity = {
                let reverse = server.reverse_deps.read().await;
                assert_eq!(reverse.keys().cloned().collect::<HashSet<_>>(), expected);
                assert!(reverse.values().all(|uris| uris.len() == 1 && uris.contains(&uri)));
                assert!(reverse.capacity() <= (count * 4).max(64));
                reverse.capacity()
            };
            assert_eq!(
                scheduling_syntax_paths(&*project.analysis.lock().await),
                expected
            );
            if matches!(count, 96 | 24 | 1) {
                eprintln!(
                    "cycle {cycle}, {count} dependencies: liveness={syntax_capacity}, reverse={reverse_capacity}"
                );
            }
        }
    }
    server.forget_document(&uri).await;
    scheduling_diagnostic(&mut wire).await;
    transport.abort();
}

#[tokio::test]
async fn scheduling_syntax_lifetime_tracks_live_imports_and_revalidates_reopened_graphs() {
    use tower_lsp::LanguageServer;
    let (server, mut wire, transport) = scheduling_server().await;
    let (dir, uri) = scheduling_project();
    let mut unpruned = None;
    for version in 1..=8 {
        let name = format!("dep{version}");
        std::fs::write(
            dir.path().join(format!("{name}.tg")),
            "export fn value(): number { 42 }",
        )
        .unwrap();
        let source =
            format!("import {{ value }} from \"./{name}\"\nconst answer: number = value()");
        // Same compiler and input sequence without editor lifetime pruning.
        // This is a retained-tree comparison, not an allocator/RSS estimate.
        TangiLsp::analyse_document(
            &mut unpruned,
            &HashMap::new(),
            &uri,
            &Arc::from(source.as_str()),
            version,
            || false,
        )
        .unwrap();
        server
            .edit_document(uri.clone(), source, version, version == 1)
            .await;
        let diagnostic = scheduling_diagnostic(&mut wire).await;
        assert_eq!(diagnostic["version"], version);
        assert!(
            diagnostic["diagnostics"]
                .as_array()
                .unwrap()
                .iter()
                .all(|d| d["severity"] != 1),
            "{diagnostic}"
        );
    }
    let project = server.inputs.lock().await.open[&uri].project.clone();
    let retained = scheduling_syntax_paths(&*project.analysis.lock().await);
    let baseline = scheduling_syntax_paths(&unpruned);
    eprintln!(
        "rotating 8 imports: retained dependency trees, unpruned={} live={}",
        baseline.len(),
        retained.len()
    );
    assert_eq!(baseline.len(), 8);
    assert_eq!(
        retained,
        HashSet::from([dir.path().join("dep8.tg").canonicalize().unwrap()])
    );

    // A second document keeps the same dependency alive when the first closes.
    let other = Url::from_file_path(dir.path().join("other.tg")).unwrap();
    let source = "import { value } from \"./dep8\"\nconst answer: number = value()";
    server.edit_document(other.clone(), source, 1, true).await;
    scheduling_diagnostic(&mut wire).await;
    server.forget_document(&uri).await;
    scheduling_diagnostic(&mut wire).await;
    assert_eq!(
        scheduling_syntax_paths(&*project.analysis.lock().await),
        retained
    );
    server
        .edit_document(other.clone(), "const detached = true", 2, false)
        .await;
    scheduling_diagnostic(&mut wire).await;
    assert!(scheduling_syntax_paths(&*project.analysis.lock().await).is_empty());

    // The released tree must not supply stale signatures after reopening.
    std::fs::write(
        dir.path().join("dep8.tg"),
        "export fn value(): string { \"fresh\" }",
    )
    .unwrap();
    server.edit_document(other.clone(), source, 3, false).await;
    let diagnostic = scheduling_diagnostic(&mut wire).await;
    assert!(
        diagnostic["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["severity"] == 1)
    );
    let hover = server
        .hover(tower_lsp::lsp_types::HoverParams {
            text_document_position_params: tower_lsp::lsp_types::TextDocumentPositionParams {
                text_document: tower_lsp::lsp_types::TextDocumentIdentifier { uri: other.clone() },
                position: Position::new(1, 23),
            },
            work_done_progress_params: Default::default(),
        })
        .await
        .unwrap()
        .unwrap();
    assert!(serde_json::to_string(&hover).unwrap().contains("string"));
    server.forget_document(&other).await;
    scheduling_diagnostic(&mut wire).await;
    assert!(scheduling_syntax_paths(&*project.analysis.lock().await).is_empty());
    transport.abort();
}

#[tokio::test]
async fn scheduling_close_prunes_trees_populated_by_obsolete_worker() {
    let (server, mut wire, transport) = scheduling_server().await;
    let (dir, uri) = scheduling_project();
    let other = Url::from_file_path(dir.path().join("other.tg")).unwrap();
    std::fs::write(
        dir.path().join("dep.tg"),
        "export fn value(): number { 42 }",
    )
    .unwrap();
    server
        .edit_document(other, "const keep_project = true", 1, true)
        .await;
    scheduling_diagnostic(&mut wire).await;
    server
        .edit_document(uri.clone(), "const answer = 1", 1, true)
        .await;
    scheduling_diagnostic(&mut wire).await;
    let project = server.inputs.lock().await.open[&uri].project.clone();
    let (reached, resume) = scheduling_pause(&project).await;
    let editing = {
        let server = server.clone();
        let uri = uri.clone();
        tokio::spawn(async move {
            server
                .edit_document(
                    uri,
                    "import { value } from \"./dep\"\nconst answer = value()",
                    2,
                    false,
                )
                .await;
        })
    };
    reached.await.unwrap();
    // Close must complete while the worker still owns the compiler.
    server.forget_document(&uri).await;
    let close = scheduling_diagnostic(&mut wire).await;
    assert!(close["version"].is_null());
    resume.send(()).unwrap();
    editing.await.unwrap();
    assert!(!server.documents.read().await.contains_key(&uri));
    assert!(scheduling_syntax_paths(&*project.analysis.lock().await).is_empty());
    transport.abort();
}

#[tokio::test]
async fn scheduling_idle_compiler_has_no_debounce_timer() {
    let input = Input {
        source: Arc::from("const answer = 1"),
        version: 1,
        project: Arc::default(),
        root: PathBuf::new(),
        cancelled: tokio::sync::watch::channel(false).0,
        requests: Arc::default(),
    };
    let mut context = std::task::Context::from_waker(std::task::Waker::noop());
    // Poll once: an uncontended compiler must be available immediately,
    // regardless of the runtime clock. A debounce sleep fails this assertion.
    let mut compiler = std::pin::pin!(input.compiler());
    let guard = match compiler.as_mut().poll(&mut context) {
        std::task::Poll::Ready(Some(guard)) => guard,
        _ => panic!("idle analysis must not wait for a burst timer"),
    };
    drop(guard);
    // The overlap-only path does wait, but supersession wakes it immediately.
    let mut overlapping = std::pin::pin!(Input::coalesce_edit(input.cancelled.subscribe()));
    assert!(overlapping.as_mut().poll(&mut context).is_pending());
    input.cancelled.send_replace(true);
    assert_eq!(
        overlapping.as_mut().poll(&mut context),
        std::task::Poll::Ready(false)
    );
}

#[tokio::test]
async fn scheduling_unrelated_project_and_reads_remain_responsive() {
    use tower_lsp::LanguageServer;
    let (server, mut wire, transport) = scheduling_server().await;
    let (_a, a) = scheduling_project();
    let (_b, b) = scheduling_project();
    server
        .edit_document(a.clone(), "const answer = 42", 1, true)
        .await;
    scheduling_diagnostic(&mut wire).await;
    let project = server.inputs.lock().await.open[&a].project.clone();
    let (reached, resume) = scheduling_pause(&project).await;
    let editing = {
        let server = server.clone();
        let a = a.clone();
        tokio::spawn(async move {
            server.edit_document(a, "const answer = 43", 2, false).await;
        })
    };
    reached.await.unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        server
            .edit_document(b.clone(), "const independent = 1", 1, true)
            .await;
        let hover = server
            .hover(tower_lsp::lsp_types::HoverParams {
                text_document_position_params: tower_lsp::lsp_types::TextDocumentPositionParams {
                    text_document: tower_lsp::lsp_types::TextDocumentIdentifier { uri: b.clone() },
                    position: Position::new(0, 7),
                },
                work_done_progress_params: Default::default(),
            })
            .await
            .unwrap();
        assert!(hover.is_some());
    })
    .await
    .expect("unrelated analysis and reads must not wait for project A");
    let notification = scheduling_diagnostic(&mut wire).await;
    assert_eq!(notification["uri"], b.as_str());
    assert_eq!(notification["version"], 1);
    resume.send(()).unwrap();
    editing.await.unwrap();
    assert_eq!(scheduling_diagnostic(&mut wire).await["version"], 2);
    transport.abort();
}

#[tokio::test]
async fn scheduling_rapid_edits_discard_inflight_and_queued_versions() {
    let (server, mut wire, transport) = scheduling_server().await;
    let (_dir, uri) = scheduling_project();
    server
        .edit_document(uri.clone(), "const answer = 1", 1, true)
        .await;
    scheduling_diagnostic(&mut wire).await;
    let project = server.inputs.lock().await.open[&uri].project.clone();
    let (reached, resume) = scheduling_pause(&project).await;
    let spawn_edit = |version| {
        let server = server.clone();
        let uri = uri.clone();
        tokio::spawn(async move {
            server
                .edit_document(uri, format!("const answer = {version}"), version, false)
                .await;
        })
    };
    let first = spawn_edit(2);
    reached.await.unwrap();
    let second = spawn_edit(3);
    scheduling_accepted(&server, &uri, 3).await;
    let superseded_source = Arc::downgrade(&server.inputs.lock().await.open[&uri].source);
    let waiting_reader = {
        let server = server.clone();
        let uri = uri.clone();
        tokio::spawn(async move {
            server.await_document(&uri).await;
            server.documents.read().await[&uri].version
        })
    };
    let third = spawn_edit(4);
    scheduling_accepted(&server, &uri, 4).await;
    tokio::time::timeout(std::time::Duration::from_secs(2), second)
        .await
        .expect("superseded edits must release their source without waiting for the compiler")
        .unwrap();
    assert!(superseded_source.upgrade().is_none());
    resume.send(()).unwrap();
    first.await.unwrap();
    third.await.unwrap();
    assert_eq!(waiting_reader.await.unwrap(), 4);
    assert_eq!(scheduling_diagnostic(&mut wire).await["version"], 4);
    assert_eq!(
        server.documents.read().await[&uri].content.as_ref(),
        "const answer = 4"
    );
    transport.abort();
}

#[test]
fn scheduling_superseded_parse_skips_semantic_work() {
    let (_dir, uri) = scheduling_project();
    let polls = std::cell::Cell::new(0);
    let mut cache = None;
    let result = TangiLsp::analyse_document(
        &mut cache,
        &HashMap::new(),
        &uri,
        &Arc::from("const answer = 42"),
        1,
        || {
            polls.set(polls.get() + 1);
            polls.get() > 1
        },
    );
    assert!(result.is_none());
    assert!(
        cache.is_none(),
        "cancelled parsing must not construct a compiler"
    );
}

#[tokio::test]
async fn scheduling_unrelated_overlay_does_not_repeat_semantic_analysis() {
    let (server, mut wire, transport) = scheduling_server().await;
    let (dir, uri) = scheduling_project();
    server
        .edit_document(uri.clone(), "const answer = 1", 1, true)
        .await;
    scheduling_diagnostic(&mut wire).await;
    let project = server.inputs.lock().await.open[&uri].project.clone();
    let (reached, resume) = scheduling_pause(&project).await;
    let editing = {
        let server = server.clone();
        let uri = uri.clone();
        tokio::spawn(async move {
            server
                .edit_document(uri, "const answer = 2", 2, false)
                .await;
        })
    };
    reached.await.unwrap();
    let other = Url::from_file_path(dir.path().join("other.tg")).unwrap();
    let opening = {
        let server = server.clone();
        let other = other.clone();
        tokio::spawn(async move {
            server
                .edit_document(other, "const independent = true", 1, true)
                .await;
        })
    };
    scheduling_accepted(&server, &other, 1).await;
    resume.send(()).unwrap();
    editing.await.unwrap();
    opening.await.unwrap();
    let first = scheduling_diagnostic(&mut wire).await;
    let second = scheduling_diagnostic(&mut wire).await;
    assert_eq!(first["uri"], uri.as_str());
    assert_eq!(first["version"], 2);
    assert_eq!(second["uri"], other.as_str());
    assert_eq!(
        project.analyses.load(std::sync::atomic::Ordering::Relaxed),
        3
    );
    transport.abort();
}

#[tokio::test]
async fn scheduling_close_and_reopen_do_not_resurrect_old_analysis() {
    let (server, mut wire, transport) = scheduling_server().await;
    let (_dir, uri) = scheduling_project();
    server
        .edit_document(uri.clone(), "const old = 1", 1, true)
        .await;
    scheduling_diagnostic(&mut wire).await;
    let project = server.inputs.lock().await.open[&uri].project.clone();
    let (reached, resume) = scheduling_pause(&project).await;
    let editing = {
        let server = server.clone();
        let uri = uri.clone();
        tokio::spawn(async move { server.edit_document(uri, "const old = 2", 2, false).await })
    };
    reached.await.unwrap();
    server.forget_document(&uri).await;
    let close = scheduling_diagnostic(&mut wire).await;
    assert!(close["version"].is_null());
    assert_eq!(close["diagnostics"], serde_json::json!([]));
    assert!(!server.documents.read().await.contains_key(&uri));
    let reopening = {
        let server = server.clone();
        let uri = uri.clone();
        tokio::spawn(async move {
            server
                .edit_document(uri, "const fresh = true", 1, true)
                .await
        })
    };
    scheduling_accepted(&server, &uri, 1).await;
    resume.send(()).unwrap();
    editing.await.unwrap();
    reopening.await.unwrap();
    assert_eq!(scheduling_diagnostic(&mut wire).await["version"], 1);
    assert_eq!(
        server.documents.read().await[&uri].content.as_ref(),
        "const fresh = true"
    );
    transport.abort();
}

async fn assert_unsaved_dependency_requests_wait(burst: bool) {
    use std::future::Future;
    use std::task::Poll;
    use tower_lsp::LanguageServer;

    let (server, mut wire, transport) = scheduling_server().await;
    let (dir, uri) = scheduling_project();
    let dependency = Url::from_file_path(dir.path().join("dep.tg")).unwrap();
    let original = "export fn value(): number { 1 }";
    std::fs::write(dir.path().join("dep.tg"), original).unwrap();
    server
        .edit_document(dependency.clone(), original, 1, true)
        .await;
    scheduling_diagnostic(&mut wire).await;
    server
        .edit_document(
            uri.clone(),
            "import { value } from \"./dep\"\nexport const answer = value()",
            1,
            true,
        )
        .await;
    scheduling_diagnostic(&mut wire).await;
    let project = server.inputs.lock().await.open[&dependency].project.clone();
    let mut version = 1;
    for (source, expected) in [
        ("export fn value(): string { \"unsaved\" }", Some("string")),
        ("export fn value(", None),
        (original, Some("number")),
    ] {
        let (reached, resume) = scheduling_pause(&project).await;
        let mut reached = Some(reached);
        let mut edits = Vec::new();
        let count = if burst { 4 } else { 1 };
        for edit in 0..count {
            version += 1;
            let editing_server = server.clone();
            let edited_dependency = dependency.clone();
            edits.push(tokio::spawn(async move {
                editing_server
                    .edit_document(edited_dependency, source, version, false)
                    .await;
            }));
            scheduling_accepted(&server, &dependency, version).await;
            if edit == 0 {
                tokio::time::timeout(std::time::Duration::from_secs(5), async {
                    // The first worker is paused before publication; later
                    // versions are accepted without releasing its compiler.
                    reached.take().unwrap().await.unwrap();
                })
                .await
                .unwrap();
            }
        }
        let mut hover = Box::pin(
            server.hover(
                serde_json::from_value(serde_json::json!({
                    "textDocument": { "uri": uri },
                    "position": { "line": 1, "character": 15 }
                }))
                .unwrap(),
            ),
        );
        std::future::poll_fn(|cx| {
            assert!(
                hover.as_mut().poll(cx).is_pending(),
                "importer request returned before unsaved dependency publication"
            );
            Poll::Ready(())
        })
        .await;
        resume.send(()).unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            for edit in edits {
                edit.await.unwrap();
            }
            let answer = hover.await.unwrap();
            if let Some(expected) = expected {
                assert!(
                    serde_json::to_string(&answer).unwrap().contains(expected),
                    "{answer:?}"
                );
            }
        })
        .await
        .expect("dependency cascade or waiting request deadlocked");
        let mut imported = false;
        let mut dependency_published = false;
        while !imported || !dependency_published {
            let publication = scheduling_diagnostic(&mut wire).await;
            if publication["uri"] == uri.as_str() {
                imported = true;
                assert_eq!(publication["version"], 1);
                assert_eq!(
                    publication["diagnostics"].as_array().unwrap().is_empty(),
                    expected.is_some(),
                    "{publication}"
                );
            } else if publication["uri"] == dependency.as_str() {
                dependency_published = true;
                assert_eq!(publication["version"], version);
            }
        }
        assert!(server.inputs.lock().await.pending.is_empty());
        assert_eq!(
            std::fs::read_to_string(dir.path().join("dep.tg")).unwrap(),
            original
        );
    }
    transport.abort();
}

#[tokio::test]
async fn scheduling_unsaved_dependency_requests_wait_and_recover() {
    assert_unsaved_dependency_requests_wait(false).await;
}

#[tokio::test]
async fn scheduling_unsaved_dependency_bursts_wait_and_recover() {
    assert_unsaved_dependency_requests_wait(true).await;
}

#[tokio::test]
async fn scheduling_unsaved_transitive_hover_waits_for_intermediate_snapshot() {
    use std::task::Poll;
    use tower_lsp::LanguageServer;

    let (server, mut wire, transport) = scheduling_server().await;
    let (dir, main) = scheduling_project();
    let nested = dir.path().join("nested");
    std::fs::create_dir(&nested).unwrap();
    std::fs::write(nested.join("package.json"), "{}").unwrap();
    let leaf = Url::from_file_path(dir.path().join("leaf.tg")).unwrap();
    let middle = Url::from_file_path(nested.join("middle.tg")).unwrap();
    let original = "export fn value(): number { 1 }";
    let middle_source = "import { value } from \"../leaf\"\nexport const answer = value()";
    std::fs::write(dir.path().join("leaf.tg"), original).unwrap();
    std::fs::write(nested.join("middle.tg"), middle_source).unwrap();
    for (uri, source) in [
        (&leaf, original),
        (&middle, middle_source),
        (
            &main,
            "import { answer } from \"./nested/middle\"\nconst result = answer",
        ),
    ] {
        server.edit_document(uri.clone(), source, 1, true).await;
        scheduling_diagnostic(&mut wire).await;
    }
    let middle_project = server.inputs.lock().await.open[&middle].project.clone();
    let held = middle_project.analysis.lock().await;
    let editing = {
        let server = server.clone();
        let leaf = leaf.clone();
        tokio::spawn(async move {
            server
                .edit_document(leaf, "export fn value(): string { \"new\" }", 2, false)
                .await;
        })
    };
    scheduling_accepted(&server, &leaf, 2).await;
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            let inputs = server.inputs.lock().await;
            if !inputs.pending.contains_key(&main) && inputs.pending.contains_key(&middle) {
                break;
            }
            drop(inputs);
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let mut hover = Box::pin(
        server.hover(
            serde_json::from_value(serde_json::json!({
                "textDocument": { "uri": main }, "position": { "line": 0, "character": 10 }
            }))
            .unwrap(),
        ),
    );
    std::future::poll_fn(|cx| {
        assert!(
            hover.as_mut().poll(cx).is_pending(),
            "read stale intermediate export"
        );
        Poll::Ready(())
    })
    .await;
    drop(held);
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        editing.await.unwrap();
        let answer = hover.await.unwrap();
        assert!(
            serde_json::to_string(&answer).unwrap().contains("string"),
            "{answer:?}"
        );
    })
    .await
    .expect("intermediate publication deadlocked");
    assert!(server.inputs.lock().await.pending.is_empty());
    transport.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn scheduling_unsaved_symlink_retarget_retains_barriers_through_supersession_and_close() {
    for action in ["publish", "supersede", "close"] {
        let (server, mut wire, transport) = scheduling_server().await;
        let (dir, main) = scheduling_project();
        let old = dir.path().join("old.tg");
        let new = dir.path().join("new.tg");
        let link = dir.path().join("dep.tg");
        let original = "export fn value(): number { 1 }";
        std::fs::write(&old, original).unwrap();
        std::fs::write(&new, "export fn value(): string { \"new\" }").unwrap();
        std::os::unix::fs::symlink(&old, &link).unwrap();
        let dependency = Url::from_file_path(&link).unwrap();
        server
            .edit_document(dependency.clone(), original, 1, true)
            .await;
        scheduling_diagnostic(&mut wire).await;
        server
            .edit_document(
                main.clone(),
                "import { value } from \"./dep\"\nexport const answer: string = value()",
                1,
                true,
            )
            .await;
        scheduling_diagnostic(&mut wire).await;
        let project = server.inputs.lock().await.open[&dependency].project.clone();
        let (reached, resume) = scheduling_pause(&project).await;
        let editing = {
            let server = server.clone();
            let dependency = dependency.clone();
            tokio::spawn(async move {
                server.edit_document(dependency, original, 2, false).await;
            })
        };
        reached.await.unwrap();
        std::fs::remove_file(&link).unwrap();
        std::os::unix::fs::symlink(&new, &link).unwrap();
        let followup = match action {
            "supersede" => {
                let editing_server = server.clone();
                let dependency = dependency.clone();
                let task = tokio::spawn(async move {
                    editing_server
                        .edit_document(dependency, original, 3, false)
                        .await;
                });
                scheduling_accepted(&server, &Url::from_file_path(&link).unwrap(), 3).await;
                Some(task)
            }
            "close" => {
                let server = server.clone();
                let dependency = dependency.clone();
                Some(tokio::spawn(async move {
                    server.forget_document(&dependency).await
                }))
            }
            _ => None,
        };
        if action == "close" {
            tokio::time::timeout(std::time::Duration::from_secs(5), async {
                loop {
                    if !server.inputs.lock().await.open.contains_key(&dependency) {
                        break;
                    }
                    tokio::task::yield_now().await;
                }
            })
            .await
            .expect("close did not retire the paused input");
        }
        let waiting = {
            let server = server.clone();
            let main = main.clone();
            tokio::spawn(async move { server.await_document(&main).await })
        };
        resume.send(()).unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            editing.await.unwrap();
            if let Some(followup) = followup {
                followup.await.unwrap();
            }
            waiting.await.unwrap();
        })
        .await
        .expect("retargeted dependency stranded importer barrier");
        let mut refreshed = false;
        while !refreshed {
            let publication = scheduling_diagnostic(&mut wire).await;
            if publication["uri"] == main.as_str() {
                assert_eq!(
                    publication["diagnostics"],
                    serde_json::json!([]),
                    "{action}: {publication}"
                );
                refreshed = true;
            }
        }
        let inputs = server.inputs.lock().await;
        assert!(inputs.pending.is_empty(), "{action}");
        assert!(inputs.dependency_rechecks.is_empty(), "{action}");
        transport.abort();
    }
}

#[tokio::test]
async fn scheduling_dependency_recheck_uses_latest_overlay_and_version() {
    let (server, mut wire, transport) = scheduling_server().await;
    let (dir, uri) = scheduling_project();
    let dependency = Url::from_file_path(dir.path().join("dep.tg")).unwrap();
    let original = "export fn value(): number { 1 }";
    std::fs::write(dir.path().join("dep.tg"), original).unwrap();
    server
        .edit_document(dependency.clone(), original, 1, true)
        .await;
    scheduling_diagnostic(&mut wire).await;
    let source = "import { value } from \"./dep\"\nexport fn result(): number { value() }";
    server.edit_document(uri.clone(), source, 1, true).await;
    assert_eq!(
        scheduling_diagnostic(&mut wire).await["diagnostics"],
        serde_json::json!([])
    );
    let project = server.inputs.lock().await.open[&uri].project.clone();
    let (reached, resume) = scheduling_pause(&project).await;
    let checking = {
        let server = server.clone();
        let uri = uri.clone();
        tokio::spawn(async move { server.recheck([uri]).await })
    };
    reached.await.unwrap();
    let editing = {
        let server = server.clone();
        let dependency = dependency.clone();
        tokio::spawn(async move {
            server
                .edit_document(
                    dependency,
                    "export fn value(): string { \"changed\" }",
                    2,
                    false,
                )
                .await;
        })
    };
    scheduling_accepted(&server, &dependency, 2).await;
    resume.send(()).unwrap();
    checking.await.unwrap();
    editing.await.unwrap();
    // Drain every publication before a protocol barrier: the cascade may
    // share the retry, but no publication may expose the old clean result.
    scheduling_send(
        &mut wire,
        serde_json::json!({
            "jsonrpc": "2.0", "id": 99, "method": "textDocument/documentSymbol",
            "params": { "textDocument": { "uri": uri } }
        }),
    )
    .await;
    let mut published = HashSet::new();
    loop {
        let message = scheduling_message(&mut wire).await;
        if message["id"] == 99 {
            break;
        }
        if message["method"] != "textDocument/publishDiagnostics" {
            continue;
        }
        let notification = &message["params"];
        published.insert(notification["uri"].as_str().unwrap().to_owned());
        if notification["uri"] == uri.as_str() {
            assert_eq!(notification["version"], 1);
            assert!(!notification["diagnostics"].as_array().unwrap().is_empty());
        }
    }
    assert!(published.contains(uri.as_str()));
    assert!(published.contains(dependency.as_str()));
    transport.abort();
}

#[tokio::test]
#[ignore = "manual bounded edit-to-diagnostics latency probe"]
async fn scheduling_edit_diagnostics_p95_probe() {
    let (server, mut wire, transport) = scheduling_server().await;
    let (_dir, uri) = scheduling_project();
    server
        .edit_document(uri.clone(), "const answer = 0", 0, true)
        .await;
    scheduling_diagnostic(&mut wire).await;
    let (_other_dir, other_uri) = scheduling_project();
    server
        .edit_document(other_uri.clone(), "const busy = 1", 1, true)
        .await;
    scheduling_diagnostic(&mut wire).await;
    let other_project = server.inputs.lock().await.open[&other_uri].project.clone();
    // Deterministic contention: no machine-dependent large/slow fixture.
    let _busy = other_project.analysis.lock().await;
    let mut samples = Vec::with_capacity(40);
    for version in 1..=40 {
        let start = std::time::Instant::now();
        server
            .edit_document(
                uri.clone(),
                format!("const answer = {version}"),
                version,
                false,
            )
            .await;
        assert_eq!(scheduling_diagnostic(&mut wire).await["version"], version);
        samples.push(start.elapsed());
    }
    samples.sort_unstable();
    eprintln!(
        "edit-to-publish p95={:?} (40 warm samples; unrelated project analysis gate held)",
        samples[37]
    );
    transport.abort();
}

#[tokio::test]
async fn scheduling_protocol_open_change_read_and_close() {
    let (_server, mut wire, transport) = scheduling_server().await;
    let (_dir, uri) = scheduling_project();
    scheduling_send(
        &mut wire,
        serde_json::json!({
            "jsonrpc": "2.0", "method": "textDocument/didOpen",
            "params": { "textDocument": {
                "uri": uri, "languageId": "tangi", "version": 1,
                "text": "export fn answer(): number { 42 }"
            }}
        }),
    )
    .await;
    assert_eq!(scheduling_diagnostic(&mut wire).await["version"], 1);
    scheduling_send(
        &mut wire,
        serde_json::json!({
            "jsonrpc": "2.0", "method": "textDocument/didChange",
            "params": {
                "textDocument": { "uri": uri, "version": 3 },
                "contentChanges": [{ "text": "export fn answer(): string { \"fresh\" }" }]
            }
        }),
    )
    .await;
    assert_eq!(scheduling_diagnostic(&mut wire).await["version"], 3);
    scheduling_send(
        &mut wire,
        serde_json::json!({
            "jsonrpc": "2.0", "id": 2, "method": "textDocument/hover",
            "params": { "textDocument": { "uri": uri }, "position": { "line": 0, "character": 12 } }
        }),
    )
    .await;
    loop {
        let message = scheduling_message(&mut wire).await;
        if message["id"] == 2 {
            assert!(
                message["result"].to_string().contains("string"),
                "{message}"
            );
            break;
        }
    }
    scheduling_send(
        &mut wire,
        serde_json::json!({
            "jsonrpc": "2.0", "method": "textDocument/didClose",
            "params": { "textDocument": { "uri": uri } }
        }),
    )
    .await;
    let close = scheduling_diagnostic(&mut wire).await;
    assert!(close["version"].is_null());
    assert_eq!(close["diagnostics"], serde_json::json!([]));
    scheduling_send(
        &mut wire,
        serde_json::json!({
            "jsonrpc": "2.0", "id": 3, "method": "textDocument/hover",
            "params": { "textDocument": { "uri": uri }, "position": { "line": 0, "character": 12 } }
        }),
    )
    .await;
    let response = scheduling_message(&mut wire).await;
    assert_eq!(response["id"], 3);
    assert!(response["result"].is_null());
    transport.abort();
}

#[tokio::test]
async fn scheduling_watch_during_first_analysis_rechecks_unindexed_dependency() {
    let (server, mut wire, transport) = scheduling_server().await;
    let (dir, uri) = scheduling_project();
    let path = dir.path().join("dep.tg");
    let dependency = Url::from_file_path(&path).unwrap();
    std::fs::write(&path, "export fn value(): number { 1 }").unwrap();
    // Install the project gate before opening the first importer.
    let project = Arc::new(Project::default());
    server
        .projects
        .lock()
        .await
        .roots
        .insert(dir.path().to_path_buf(), project.clone());
    let (reached, resume) = scheduling_pause(&project).await;
    let opening = {
        let server = server.clone();
        let uri = uri.clone();
        tokio::spawn(async move {
            server
                .edit_document(
                    uri,
                    "import { value } from \"./dep\"\nexport fn result(): number { value() }",
                    1,
                    true,
                )
                .await;
        })
    };
    reached.await.unwrap();
    std::fs::write(&path, "export fn value(): string { \"changed\" }").unwrap();
    {
        let projects = server.projects.lock().await.clone();
        server
            .watched_documents(
                &projects,
                vec![tower_lsp::lsp_types::FileEvent {
                    uri: dependency,
                    typ: tower_lsp::lsp_types::FileChangeType::CHANGED,
                }],
            )
            .await;
    }
    resume.send(()).unwrap();
    opening.await.unwrap();
    let diagnostics = scheduling_diagnostic(&mut wire).await;
    assert_eq!(diagnostics["version"], 1);
    assert!(!diagnostics["diagnostics"].as_array().unwrap().is_empty());
    transport.abort();
}

#[tokio::test]
async fn scheduling_foreign_churn_revalidates_saved_and_edited_importers() {
    use tower_lsp::lsp_types::{FileChangeType, FileEvent};

    let (server, mut wire, transport) = scheduling_server().await;
    let (dir, uri) = scheduling_project();
    std::fs::write(
        dir.path().join("tsconfig.json"),
        r#"{"compilerOptions":{"types":[],"lib":["es2022"]}}"#,
    )
    .unwrap();
    let path = dir.path().join("identity.ts");
    let dependency = Url::from_file_path(&path).unwrap();
    std::fs::write(
        &path,
        "export function identity(x: number): number { return x; }",
    )
    .unwrap();
    let source =
        "import { identity } from \"./identity\"\nexport fn answer(): number { identity(42) }";
    server.edit_document(uri.clone(), source, 1, true).await;
    assert_eq!(
        scheduling_diagnostic(&mut wire).await["diagnostics"],
        serde_json::json!([])
    );
    let mut version = 1;
    for iteration in 0..12 {
        let ty = if iteration % 2 == 0 {
            "string"
        } else {
            "number"
        };
        let value = if ty == "string" { "\"changed\"" } else { "x" };
        std::fs::write(
            &path,
            format!("export function identity(x: number): {ty} {{ return {value}; }}"),
        )
        .unwrap();
        let mut watched = Box::pin(tower_lsp::LanguageServer::did_change_watched_files(
            &*server,
            tower_lsp::lsp_types::DidChangeWatchedFilesParams {
                changes: vec![FileEvent {
                    uri: dependency.clone(),
                    typ: FileChangeType::CHANGED,
                }],
            },
        ));
        assert!(
            std::future::poll_fn(|cx| std::task::Poll::Ready(
                std::future::Future::poll(watched.as_mut(), cx).is_pending()
            ))
            .await
        );
        let mut ready = Box::pin(server.await_document(&uri));
        assert!(
            std::future::poll_fn(|cx| std::task::Poll::Ready(
                std::future::Future::poll(ready.as_mut(), cx).is_pending()
            ))
            .await,
            "reads after a saved foreign edit must wait for revalidation"
        );
        if iteration % 2 == 0 {
            version += 1;
            server
                .edit_document(
                    uri.clone(),
                    format!("{source}\n// foreground edit {version}\n"),
                    version,
                    false,
                )
                .await;
        }
        watched.await;
        ready.await;
        let published = scheduling_diagnostic(&mut wire).await;
        assert_eq!(published["version"], version);
        assert_eq!(
            published["diagnostics"].as_array().unwrap().is_empty(),
            ty == "number",
            "{published}"
        );
        assert!(
            server.documents.read().await[&uri]
                .dep_paths
                .contains(&path.canonicalize().unwrap())
        );
        assert!(server.inputs.lock().await.in_flight.is_empty());
    }
    server.forget_document(&uri).await;
    scheduling_diagnostic(&mut wire).await;
    assert!(server.projects.lock().await.roots.is_empty());
    assert!(server.reverse_deps.read().await.is_empty());
    transport.abort();
}

#[tokio::test]
async fn scheduling_foreign_watch_rejects_an_in_flight_clean_result() {
    use tower_lsp::lsp_types::{FileChangeType, FileEvent};

    let (server, mut wire, transport) = scheduling_server().await;
    let (dir, uri) = scheduling_project();
    let path = dir.path().join("identity.ts");
    std::fs::write(
        &path,
        "export function identity(x: number): number { return x; }",
    )
    .unwrap();
    let source =
        "import { identity } from \"./identity\"\nexport fn answer(): number { identity(42) }";
    server.edit_document(uri.clone(), source, 1, true).await;
    scheduling_diagnostic(&mut wire).await;
    let project = server.inputs.lock().await.open[&uri].project.clone();
    let (reached, resume) = scheduling_pause(&project).await;
    let checking = {
        let server = server.clone();
        let uri = uri.clone();
        tokio::spawn(async move { server.recheck([uri]).await })
    };
    reached.await.unwrap();
    std::fs::write(
        &path,
        "export function identity(x: number): string { return \"changed\"; }",
    )
    .unwrap();
    let projects = server.projects.lock().await.clone();
    server
        .watched_documents(
            &projects,
            vec![FileEvent {
                uri: Url::from_file_path(&path).unwrap(),
                typ: FileChangeType::CHANGED,
            }],
        )
        .await;
    resume.send(()).unwrap();
    checking.await.unwrap();
    let published = scheduling_diagnostic(&mut wire).await;
    assert_eq!(published["version"], 1);
    assert!(
        !published["diagnostics"].as_array().unwrap().is_empty(),
        "{published}"
    );
    assert_eq!(
        project.analyses.load(std::sync::atomic::Ordering::Relaxed),
        3
    );
    transport.abort();
}

#[tokio::test]
async fn pipe_projections_offer_typed_fields_hover_and_definition() {
    use tower_lsp::lsp_types::{
        CompletionParams, CompletionResponse, GotoDefinitionParams, GotoDefinitionResponse,
        HoverContents, HoverParams, TextDocumentIdentifier, TextDocumentPositionParams,
    };
    let (server, _wire, transport) = scheduling_server().await;
    let uri = Url::parse("untitled:pipe-projections").unwrap();
    for keyword in ["struct", "type"] {
        let value = if keyword == "struct" {
            "User { profile: Profile { name: \"Ada\" }, email: \"a@b\" }"
        } else {
            "{ profile: { name: \"Ada\" }, email: \"a@b\" }"
        };
        let equals = if keyword == "type" { " =" } else { "" };
        let prelude = format!(
            "{keyword} Profile{equals} {{ name: string }}\n{keyword} User{equals} {{ profile: Profile, email: string }}\nconst user: User = {value}\nfn greet(name: string): string {{ name }}\nstruct Other {{ name: number, age: number }}\nconst profile = Other {{ name: 7, age: 8 }}\n"
        );
        for (stage, suffix, expected) in [
            ("user |> _.", "_.", "profile"),
            ("user |> greet(_.pro)", "_.pro", "profile"),
            ("user |> _.profile.", "_.profile.", "name"),
            ("user |> greet(_.profile.na)", "_.profile.na", "name"),
            ("user |> _.profile.ag", "_.profile.ag", ""),
            ("<input onChange={(e) => e.} />", "e.", "target"),
        ] {
            let content: Arc<str> = format!("{prelude}const _result = {stage}").into();
            let offset = content.rfind(suffix).unwrap() + suffix.len();
            let (doc, _) =
                TangiLsp::analyse_document(&mut None, &HashMap::new(), &uri, &content, 1, || false)
                    .unwrap();
            server.documents.write().await.insert(uri.clone(), doc);
            let params = TextDocumentPositionParams::new(
                TextDocumentIdentifier::new(uri.clone()),
                offset_to_position(&content, offset),
            );
            let result = server
                .handle_completion(CompletionParams {
                    text_document_position: params,
                    work_done_progress_params: Default::default(),
                    partial_result_params: Default::default(),
                    context: None,
                })
                .await
                .unwrap()
                .unwrap();
            let CompletionResponse::Array(items) = result else {
                panic!("expected completion array")
            };
            assert!(
                if expected.is_empty() {
                    items.is_empty()
                } else {
                    items.iter().any(|item| item.label == expected)
                },
                "{keyword} {stage}: {items:?}"
            );
            assert!(
                !items.iter().any(|item| item.label == "greet"),
                "{stage}: {items:?}"
            );
        }
        for statement in [
            "const _result = user |> greet(_.profile.name)",
            "test \"projection\" { const _result = user |> greet(_.profile.name)\nassert _result == \"Ada\" }",
        ] {
            let content: Arc<str> = format!("{prelude}{statement}").into();
            let offset = content.rfind("name").unwrap() + 1;
            let (doc, diagnostics) =
                TangiLsp::analyse_document(&mut None, &HashMap::new(), &uri, &content, 2, || false)
                    .unwrap();
            assert!(
                !diagnostics
                    .iter()
                    .any(|d| d.severity == Some(DiagnosticSeverity::ERROR)),
                "{diagnostics:?}"
            );
            server.documents.write().await.insert(uri.clone(), doc);
            let params = TextDocumentPositionParams::new(
                TextDocumentIdentifier::new(uri.clone()),
                offset_to_position(&content, offset),
            );
            let hover = server
                .handle_hover(HoverParams {
                    text_document_position_params: params.clone(),
                    work_done_progress_params: Default::default(),
                })
                .await
                .unwrap()
                .unwrap();
            let HoverContents::Markup(markup) = hover.contents else {
                panic!("expected markdown")
            };
            assert!(markup.value.contains("name: string"), "{}", markup.value);
            let definition = server
                .handle_goto_definition(GotoDefinitionParams {
                    text_document_position_params: params,
                    work_done_progress_params: Default::default(),
                    partial_result_params: Default::default(),
                })
                .await
                .unwrap()
                .unwrap_or_else(|| panic!("missing projected field definition for {keyword}: {statement}"));
            let GotoDefinitionResponse::Scalar(location) = definition else {
                panic!("expected field location")
            };
            assert_eq!(location.uri, uri);
            assert_eq!(location.range.start.line, 0);
            assert_eq!(
                content[position_to_offset(&content, location.range.start)
                    ..position_to_offset(&content, location.range.end)]
                    .trim(),
                "name: string",
            );
        }
    }
    transport.abort();
}

#[tokio::test]
async fn definition_at_receiver_end_still_targets_the_binding() {
    use tower_lsp::lsp_types::{
        GotoDefinitionParams, GotoDefinitionResponse, TextDocumentIdentifier,
        TextDocumentPositionParams,
    };
    let (server, _wire, transport) = scheduling_server().await;
    let uri = Url::parse("untitled:receiver.tg").unwrap();
    let content: Arc<str> =
        "struct User { name: string }\nconst user = User { name: \"Ada\" }\nconst _name = user.name"
            .into();
    let offset = content.rfind(".name").unwrap();
    let (doc, _) =
        TangiLsp::analyse_document(&mut None, &HashMap::new(), &uri, &content, 1, || false).unwrap();
    assert!(doc.member_at_offset(offset + 1).is_some());
    server.documents.write().await.insert(uri.clone(), doc);
    let definition = server
        .handle_goto_definition(GotoDefinitionParams {
            text_document_position_params: TextDocumentPositionParams::new(
                TextDocumentIdentifier::new(uri.clone()),
                offset_to_position(&content, offset),
            ),
            work_done_progress_params: Default::default(),
            partial_result_params: Default::default(),
        })
        .await
        .unwrap()
        .unwrap();
    let GotoDefinitionResponse::Scalar(location) = definition else {
        panic!("expected binding")
    };
    assert_eq!(location.uri, uri);
    assert_eq!(location.range.start.line, 1);
    transport.abort();
}

#[tokio::test]
async fn pipe_projections_resolve_fields_from_imported_return_types() {
    use tower_lsp::lsp_types::{
        GotoDefinitionParams, GotoDefinitionResponse, TextDocumentIdentifier,
        TextDocumentPositionParams,
    };
    let (server, _wire, transport) = scheduling_server().await;
    let directory = tempfile::tempdir().unwrap();
    let producer_path = directory.path().join("producer.tg");
    let producer = "struct Profile { name: string }\ntype User = { profile: Profile }\nexport fn getUser(): User { User { profile: Profile { name: \"Ada\" } } }\n";
    std::fs::write(&producer_path, producer).unwrap();
    let uri = Url::from_file_path(directory.path().join("consumer.tg")).unwrap();
    let content: Arc<str> =
        "import { getUser } from \"./producer\"\nconst _name = getUser() |> _.profile.name".into();
    let (doc, diagnostics) =
        TangiLsp::analyse_document(&mut None, &HashMap::new(), &uri, &content, 1, || false).unwrap();
    assert!(
        !diagnostics
            .iter()
            .any(|d| d.severity == Some(DiagnosticSeverity::ERROR)),
        "{diagnostics:?}"
    );
    server.documents.write().await.insert(uri.clone(), doc);
    let offset = content.rfind("name").unwrap() + 1;
    let definition = server
        .handle_goto_definition(GotoDefinitionParams {
            text_document_position_params: TextDocumentPositionParams::new(
                TextDocumentIdentifier::new(uri),
                offset_to_position(&content, offset),
            ),
            work_done_progress_params: Default::default(),
            partial_result_params: Default::default(),
        })
        .await
        .unwrap()
        .unwrap();
    let GotoDefinitionResponse::Scalar(location) = definition else {
        panic!("expected field location")
    };
    assert_eq!(location.uri, Url::from_file_path(producer_path).unwrap());
    assert_eq!(location.range.start.line, 0);
    assert_eq!(
        producer[position_to_offset(producer, location.range.start)
            ..position_to_offset(producer, location.range.end)]
            .trim(),
        "name: string",
    );
    transport.abort();
}

#[tokio::test]
async fn stdlib_audit_completions_include_new_pipe_operations() {
    use tower_lsp::lsp_types::{
        CompletionParams, CompletionResponse, TextDocumentIdentifier, TextDocumentPositionParams,
    };
    let (server, _wire, transport) = scheduling_server().await;
    let uri = Url::parse("untitled:stdlib-audit").unwrap();
    for (content, label) in [
        ("const _value = String.to", "toArray"),
        ("const _value = String.replace", "replaceAll"),
        ("const _value = Map.map", "mapValues"),
        ("const _value = Set.fi", "filter"),
        ("const _value = Option.unwrap", "unwrapOrElse"),
        ("const _value = Result.unwrap", "unwrapOrElse"),
        (
            "const value = Set.fromArray([1, 2])\nconst _value = value |> ma",
            "map",
        ),
    ] {
        let content: Arc<str> = content.into();
        let (doc, _) =
            TangiLsp::analyse_document(&mut None, &HashMap::new(), &uri, &content, 1, || false)
                .unwrap();
        server.documents.write().await.insert(uri.clone(), doc);
        let result = server
            .handle_completion(CompletionParams {
                text_document_position: TextDocumentPositionParams::new(
                    TextDocumentIdentifier::new(uri.clone()),
                    offset_to_position(&content, content.len()),
                ),
                work_done_progress_params: Default::default(),
                partial_result_params: Default::default(),
                context: None,
            })
            .await
            .unwrap()
            .unwrap();
        let CompletionResponse::Array(items) = result else {
            panic!("expected completion array")
        };
        assert!(
            items.iter().any(|item| item.label == label),
            "{content}: {items:?}"
        );
    }
    transport.abort();
}

#[tokio::test]
async fn scheduling_recheck_batch_does_not_block_independent_project() {
    let (server, mut wire, transport) = scheduling_server().await;
    let (_a_dir, a) = scheduling_project();
    let (_b_dir, b) = scheduling_project();
    for uri in [&a, &b] {
        server
            .edit_document(uri.clone(), "const answer = 1", 1, true)
            .await;
        scheduling_diagnostic(&mut wire).await;
    }
    let project = server.inputs.lock().await.open[&a].project.clone();
    let held = project.analysis.lock().await;
    let rechecking = {
        let server = server.clone();
        let a = a.clone();
        let b = b.clone();
        tokio::spawn(async move { server.recheck([a, b]).await })
    };
    let diagnostic = scheduling_diagnostic(&mut wire).await;
    assert_eq!(diagnostic["uri"], b.as_str());
    assert_eq!(diagnostic["version"], 1);
    drop(held);
    rechecking.await.unwrap();
    assert_eq!(scheduling_diagnostic(&mut wire).await["uri"], a.as_str());
    transport.abort();
}

#[tokio::test]
async fn scheduling_duplicate_queued_rechecks_share_fresh_analysis() {
    let (server, mut wire, transport) = scheduling_server().await;
    let (dir, uri) = scheduling_project();
    let dependency = dir.path().join("dep.tg");
    std::fs::write(&dependency, "export fn value(): number { 1 }").unwrap();
    server
        .edit_document(
            uri.clone(),
            "import { value } from \"./dep\"\nconst answer: number = value()",
            1,
            true,
        )
        .await;
    scheduling_diagnostic(&mut wire).await;
    let project = server.inputs.lock().await.open[&uri].project.clone();
    let held = project.analysis.lock().await;
    std::fs::write(&dependency, "export fn value(): string { \"changed\" }").unwrap();
    let rechecking = {
        let server = server.clone();
        let uri = uri.clone();
        tokio::spawn(async move {
            tokio::join!(
                server.update_document(uri.clone()),
                server.update_document(uri.clone()),
                server.update_document(uri),
            );
        })
    };
    let requests = server.inputs.lock().await.open[&uri].requests.clone();
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        while requests
            .requested
            .load(std::sync::atomic::Ordering::Relaxed)
            < 4
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    drop(held);
    rechecking.await.unwrap();
    let diagnostic = scheduling_diagnostic(&mut wire).await;
    assert!(
        diagnostic["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["severity"] == 1),
        "{diagnostic}"
    );
    assert_eq!(
        project.analyses.load(std::sync::atomic::Ordering::Relaxed),
        2
    );
    transport.abort();
}

#[tokio::test]
async fn scheduling_in_flight_overlay_survives_replacement_and_close() {
    let (server, mut wire, transport) = scheduling_server().await;
    let (_dir, uri) = scheduling_project();
    server.edit_document(uri.clone(), "const answer = 1", 1, true).await;
    scheduling_diagnostic(&mut wire).await;
    let first = server.inputs.lock().await.overlays.clone();
    server.edit_document(uri.clone(), "const answer = 2", 2, false).await;
    scheduling_diagnostic(&mut wire).await;
    let second = server.inputs.lock().await.overlays.clone();
    server.forget_document(&uri).await;
    assert_eq!(&*first[&uri], "const answer = 1");
    assert_eq!(&*second[&uri], "const answer = 2");
    assert!(!server.inputs.lock().await.overlays.contains_key(&uri));
    transport.abort();
}

#[test]
fn scheduling_dependency_overlay_uses_canonical_file_url_identity() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("dep.tg");
    std::fs::write(&path, "export const value = 1").unwrap();
    let canonical = path.canonicalize().unwrap();
    let uri = Url::from_file_path(&canonical).unwrap();
    // On Windows this round trip drops the canonical verbatim prefix.
    let client_uri = Url::from_file_path(uri.to_file_path().unwrap()).unwrap();
    let source: Arc<str> = Arc::from("export const value = \"unsaved\"");
    let unrelated = Url::from_file_path(dir.path().join("other.tg")).unwrap();
    let retained = TangiLsp::dependency_overlays(
        &HashMap::from([
            (client_uri.clone(), source.clone()),
            (unrelated.clone(), Arc::from("const unrelated = true")),
        ]),
        &HashSet::from([canonical]),
    );
    assert!(Arc::ptr_eq(&retained[&client_uri], &source));
    assert!(!retained.contains_key(&unrelated));
}

#[tokio::test]
async fn scheduling_background_batch_yields_to_same_project_edit() {
    let (server, mut wire, transport) = scheduling_server().await;
    let (dir, foreground) = scheduling_project();
    server
        .edit_document(foreground.clone(), "const answer = 1", 1, true)
        .await;
    scheduling_diagnostic(&mut wire).await;
    let mut batch = Vec::new();
    for name in ["a", "b", "c", "d"] {
        let uri = Url::from_file_path(dir.path().join(format!("{name}.tg"))).unwrap();
        server
            .edit_document(uri.clone(), "const background = 1", 1, true)
            .await;
        scheduling_diagnostic(&mut wire).await;
        batch.push(uri);
    }
    let first = batch[0].clone();
    let project = server.inputs.lock().await.open[&foreground].project.clone();
    let held = project.analysis.lock().await;
    let rechecking = {
        let server = server.clone();
        tokio::spawn(async move { server.recheck(batch).await })
    };
    // Wait until the first background acquisition has joined the queue.
    let requests = server.inputs.lock().await.open[&first].requests.clone();
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        while requests
            .requested
            .load(std::sync::atomic::Ordering::Relaxed)
            < 2
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let editing = {
        let server = server.clone();
        let foreground = foreground.clone();
        tokio::spawn(async move {
            server
                .edit_document(foreground, "const answer: number = \"wrong\"", 2, false)
                .await;
        })
    };
    scheduling_accepted(&server, &foreground, 2).await;
    let requests = server.inputs.lock().await.open[&foreground]
        .requests
        .clone();
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        while requests
            .requested
            .load(std::sync::atomic::Ordering::Relaxed)
            < 1
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    drop(held);
    assert_eq!(
        scheduling_diagnostic(&mut wire).await["uri"],
        first.as_str()
    );
    let diagnostic = scheduling_diagnostic(&mut wire).await;
    assert_eq!(diagnostic["uri"], foreground.as_str());
    assert_eq!(diagnostic["version"], 2);
    assert!(
        diagnostic["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["severity"] == 1)
    );
    editing.await.unwrap();
    rechecking.await.unwrap();
    transport.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn scheduling_typescript_completion_releases_documents_before_checker_wait() {
    let (server, mut wire, transport) = scheduling_server().await;
    let (dir, uri) = scheduling_project();
    let package = dir.path().join("widgets");
    std::fs::create_dir(&package).unwrap();
    std::fs::write(
        package.join("package.json"),
        r#"{"name":"widgets","exports":{".":{"source":"./index.ts"}}}"#,
    )
    .unwrap();
    std::fs::write(package.join("index.ts"), "export const widget = 1;").unwrap();
    std::fs::write(
        dir.path().join("package.json"),
        r#"{"dependencies":{"widgets":"workspace:*"}}"#,
    )
    .unwrap();
    std::fs::create_dir(dir.path().join("node_modules")).unwrap();
    std::os::unix::fs::symlink(&package, dir.path().join("node_modules/widgets")).unwrap();
    server.edit_document(uri.clone(), "\n", 1, true).await;
    scheduling_diagnostic(&mut wire).await;
    let cache = server.inputs.lock().await.open[&uri]
        .project
        .linked_exports
        .clone();
    let weak = Arc::downgrade(&cache);
    let locked = cache.clone().lock_owned().await;
    drop(cache);
    let params = tower_lsp::lsp_types::CompletionParams {
        text_document_position: tower_lsp::lsp_types::TextDocumentPositionParams {
            text_document: tower_lsp::lsp_types::TextDocumentIdentifier { uri: uri.clone() },
            position: Position::new(0, 0),
        },
        work_done_progress_params: Default::default(),
        partial_result_params: Default::default(),
        context: None,
    };
    let completing = {
        let server = server.clone();
        let request = params.clone();
        tokio::spawn(async move { server.handle_completion(request).await })
    };
    tokio::task::yield_now().await;
    tokio::time::timeout(
        std::time::Duration::from_secs(1),
        server.edit_document(uri.clone(), "const newest = 42", 2, false),
    )
    .await
    .expect("TypeScript completion blocked edit publication");
    assert_eq!(scheduling_diagnostic(&mut wire).await["version"], 2);
    drop(locked);
    let stale = completing.await.unwrap().unwrap_err();
    assert!(stale.message.contains("Completion inputs changed"));
    let result = server.handle_completion(params).await.unwrap().unwrap();
    let tower_lsp::lsp_types::CompletionResponse::Array(items) = result else {
        panic!("expected completion array");
    };
    assert!(items.iter().any(|item| item.label == "widget"));
    server.forget_document(&uri).await;
    assert!(
        weak.upgrade().is_none(),
        "last closed project retained export index"
    );
    transport.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn scheduling_open_linked_package_prefers_bare_import_over_relative_path() {
    let (server, mut wire, transport) = scheduling_server().await;
    let (dir, uri) = scheduling_project();
    let package = dir.path().join("packages/widgets");
    std::fs::create_dir_all(&package).unwrap();
    std::fs::write(
        package.join("package.json"),
        r#"{"name":"@demo/widgets","exports":{".":{"tangi":"./index.tg"}}}"#,
    )
    .unwrap();
    let source = "export const publicWidget = 1\n";
    let entry = package.join("index.tg");
    std::fs::write(&entry, source).unwrap();
    std::fs::write(
        dir.path().join("package.json"),
        r#"{"dependencies":{"@demo/widgets":"workspace:*"}}"#,
    )
    .unwrap();
    let scope = dir.path().join("node_modules/@demo");
    std::fs::create_dir_all(&scope).unwrap();
    std::os::unix::fs::symlink(&package, scope.join("widgets")).unwrap();
    server.edit_document(uri.clone(), "\n", 1, true).await;
    scheduling_diagnostic(&mut wire).await;
    server
        .edit_document(Url::from_file_path(entry).unwrap(), source, 1, true)
        .await;
    scheduling_diagnostic(&mut wire).await;
    let result = server
        .handle_completion(tower_lsp::lsp_types::CompletionParams {
            text_document_position: tower_lsp::lsp_types::TextDocumentPositionParams {
                text_document: tower_lsp::lsp_types::TextDocumentIdentifier { uri },
                position: Position::new(0, 0),
            },
            work_done_progress_params: Default::default(),
            partial_result_params: Default::default(),
            context: None,
        })
        .await
        .unwrap()
        .unwrap();
    let tower_lsp::lsp_types::CompletionResponse::Array(items) = result else {
        panic!("expected completion array");
    };
    let matches: Vec<_> = items
        .iter()
        .filter(|item| item.label == "publicWidget")
        .collect();
    assert_eq!(matches.len(), 1, "{matches:?}");
    assert_eq!(
        matches[0].additional_text_edits.as_ref().unwrap()[0].new_text,
        "import { publicWidget } from \"@demo/widgets\"\n"
    );
    transport.abort();
}

#[tokio::test]
async fn record_literal_completion_offers_only_missing_keys() {
    use tower_lsp::lsp_types::{
        CompletionParams, CompletionResponse, CompletionTextEdit, TextDocumentIdentifier,
        TextDocumentPositionParams,
    };

    let (server, mut wire, transport) = scheduling_server().await;
    let (_dir, uri) = scheduling_project();
    let declarations = "struct User { name: string, age: number, active: boolean }\n\
                        struct Child { label: string, count: number }\n\
                        struct Parent { child: Child, other: number }\n\
                        struct Metadata { type: string, count: number }\n";
    for (version, (literal, expected)) in [
        ("User { | }", vec!["active", "age", "name"]),
        (r#"User { name: "},", | age: 2 }"#, vec!["active"]),
        ("User { name, a| }", vec!["active", "age"]),
        ("Parent { child: Child { l| }, other: 2 }", vec!["label"]),
        ("User { name: choose(1, 2), | }", vec!["active", "age"]),
        ("User { name: \"Ada\", |", vec!["active", "age"]),
        ("User { name: \"Ada\", age: 2, active: true, | }", vec![]),
        ("User { zz| }", vec![]),
        ("User { name: \"Ada\", /* }, */ | }", vec!["active", "age"]),
        ("Metadata { c| }", vec!["count"]),
        ("Metadata { type: \"x\", | }", vec!["count"]),
        ("User { name: \"🙂\", a| }", vec!["active", "age"]),
    ]
    .into_iter()
    .enumerate()
    {
        let marked = format!("{declarations}const _user = {literal}");
        let offset = marked.find('|').unwrap();
        let source = marked.replacen('|', "", 1);
        server
            .edit_document(
                uri.clone(),
                source.as_str(),
                version as i32 + 1,
                version == 0,
            )
            .await;
        scheduling_diagnostic(&mut wire).await;
        let result = server
            .handle_completion(CompletionParams {
                text_document_position: TextDocumentPositionParams {
                    text_document: TextDocumentIdentifier { uri: uri.clone() },
                    position: offset_to_position(&source, offset),
                },
                work_done_progress_params: Default::default(),
                partial_result_params: Default::default(),
                context: Some(tower_lsp::lsp_types::CompletionContext {
                    trigger_kind: tower_lsp::lsp_types::CompletionTriggerKind::TRIGGER_CHARACTER,
                    trigger_character: Some(" ".into()),
                }),
            })
            .await
            .unwrap()
            .unwrap_or_else(|| panic!("missing completion response for {literal}"));
        let CompletionResponse::Array(items) = result else {
            panic!("expected completion array");
        };
        let mut labels: Vec<_> = items.iter().map(|item| item.label.as_str()).collect();
        labels.sort_unstable();
        assert_eq!(labels, expected, "{literal}");
        for item in items {
            let Some(CompletionTextEdit::Edit(edit)) = item.text_edit else {
                panic!("field completion must replace the typed prefix");
            };
            assert_eq!(edit.new_text, format!("{}: ${{1}}", item.label));
            assert_eq!(edit.range.end, offset_to_position(&source, offset));
            assert_eq!(
                edit.range.start,
                offset_to_position(
                    &source,
                    offset - word_prefix_at_offset(&source, offset).len()
                )
            );
            assert_eq!(
                item.insert_text_format,
                Some(tower_lsp::lsp_types::InsertTextFormat::SNIPPET)
            );
            assert!(item.detail.is_some());
        }
    }
    transport.abort();
}

#[tokio::test]
async fn record_literal_completion_preserves_existing_colon_and_value_context() {
    use tower_lsp::lsp_types::{
        CompletionParams, CompletionResponse, CompletionTextEdit, TextDocumentIdentifier,
        TextDocumentPositionParams,
    };

    let (server, mut wire, transport) = scheduling_server().await;
    let (_dir, uri) = scheduling_project();
    for (version, literal) in [
        r#"User { na|me: "Ada" }"#,
        r#"User { age: 2,na|me: "Ada" }"#,
        r#"User { name: val| }"#,
        r#"User { ..val| }"#,
    ]
    .into_iter()
    .enumerate()
    {
        let marked = format!(
            "struct User {{ name: string, age: number }}\nconst value = \"Ada\"\nconst _user = {literal}"
        );
        let offset = marked.find('|').unwrap();
        let source = marked.replacen('|', "", 1);
        server
            .edit_document(
                uri.clone(),
                source.as_str(),
                version as i32 + 1,
                version == 0,
            )
            .await;
        scheduling_diagnostic(&mut wire).await;
        let result = server
            .handle_completion(CompletionParams {
                text_document_position: TextDocumentPositionParams {
                    text_document: TextDocumentIdentifier { uri: uri.clone() },
                    position: offset_to_position(&source, offset),
                },
                work_done_progress_params: Default::default(),
                partial_result_params: Default::default(),
                context: None,
            })
            .await
            .unwrap()
            .unwrap();
        let CompletionResponse::Array(items) = result else {
            panic!("expected completion array");
        };
        if literal.contains("na|me") {
            assert_eq!(items.len(), 1);
            assert_eq!(items[0].label, "name");
            let Some(CompletionTextEdit::Edit(edit)) = &items[0].text_edit else {
                panic!("expected prefix replacement");
            };
            assert_eq!(edit.new_text, "name");
            assert_eq!(edit.range.start, offset_to_position(&source, offset - 2));
            assert_eq!(edit.range.end, offset_to_position(&source, offset + 2));
        } else {
            assert!(items.iter().any(|item| item.label == "value"), "{literal}");
            assert!(!items.iter().any(|item| item.label == "name"), "{literal}");
        }
    }
    transport.abort();
}

/// Each server has an isolated project/cache, like a fresh editor profile. The
/// package links deliberately live above the consumer, as in a hoisted workspace.
#[cfg(unix)]
#[tokio::test]
async fn mixed_monorepo_editor_survives_dependency_repair_and_restart() {
    use tower_lsp::LanguageServer;
    use tower_lsp::lsp_types::{CompletionResponse, GotoDefinitionResponse};

    let dir = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let app = dir.path().join("apps/web");
    let library = dir.path().join("packages/math");
    let foreign = dir.path().join("packages/foreign");
    for path in [
        &app,
        &library,
        &foreign,
        &dir.path().join("node_modules/@demo"),
    ] {
        std::fs::create_dir_all(path).unwrap();
    }
    for (path, manifest) in [
        (
            dir.path(),
            r#"{"private":true,"workspaces":["apps/*","packages/*"]}"#,
        ),
        (
            app.as_path(),
            r#"{"dependencies":{"@demo/math":"workspace:*","@demo/foreign":"workspace:*"}}"#,
        ),
        (
            library.as_path(),
            r#"{"name":"@demo/math","exports":{".":{"tangi":"./index.tg"}}}"#,
        ),
        (
            foreign.as_path(),
            r#"{"name":"@demo/foreign","exports":{".":{"source":"./index.ts"}}}"#,
        ),
    ] {
        std::fs::write(path.join("package.json"), manifest).unwrap();
    }
    for (name, path) in [("math", &library), ("foreign", &foreign)] {
        std::os::unix::fs::symlink(path, dir.path().join("node_modules/@demo").join(name)).unwrap();
    }
    let dependency = library.join("index.tg");
    let original = "export fn read(): number { 42 }\n";
    std::fs::write(&dependency, original).unwrap();
    std::fs::write(
        foreign.join("index.ts"),
        "export function echo(value: number): number { return value; }\n",
    )
    .unwrap();
    let uri = Url::from_file_path(app.join("main.tg")).unwrap();
    let dependency_uri = Url::from_file_path(&dependency).unwrap();
    let source = concat!(
        "import { read } from \"@demo/math\"\n",
        "import { echo } from \"@demo/foreign\"\n",
        "const answer: number = read()\n",
        "export const echoed = echo(answer)\n",
        "export const mapped = [1, 2] |> Array.map((x) => x + 1)\n",
    );
    std::fs::write(app.join("main.tg"), source).unwrap();

    for restart in 0..2 {
        let (server, mut wire, transport) = scheduling_server().await;
        server.edit_document(uri.clone(), source, 1, true).await;
        let publication = scheduling_diagnostic(&mut wire).await;
        assert!(
            publication["diagnostics"].as_array().unwrap().is_empty(),
            "{publication}"
        );

        for (path, replacement, broken) in [
            (
                dependency.clone(),
                "export fn read(): string { \"changed\" }\n",
                true,
            ),
            (dependency.clone(), original, false),
            (
                foreign.join("index.ts"),
                "export function echo(value: string): string { return value; }\n",
                true,
            ),
            (
                foreign.join("index.ts"),
                "export function echo(value: number): number { return value; }\n",
                false,
            ),
        ] {
            std::fs::write(&path, replacement).unwrap();
            server
                .did_change_watched_files(
                    serde_json::from_value(serde_json::json!({
                        "changes": [{"uri": Url::from_file_path(&path).unwrap(), "type": 2}]
                    }))
                    .unwrap(),
                )
                .await;
            let publication = scheduling_diagnostic(&mut wire).await;
            assert_eq!(publication["uri"], uri.as_str());
            assert_eq!(publication["version"], 1);
            assert_eq!(
                publication["diagnostics"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|d| d["severity"] == 1),
                broken,
                "restart {restart}: {publication}"
            );
            let definition = server
                .goto_definition(
                    serde_json::from_value(serde_json::json!({
                        "textDocument": {"uri": uri},
                        "position": offset_to_position(source, source.find("read()").unwrap())
                    }))
                    .unwrap(),
                )
                .await
                .unwrap()
                .unwrap();
            let GotoDefinitionResponse::Scalar(location) = definition else {
                panic!("expected package definition");
            };
            assert_eq!(location.uri, dependency_uri);
        }

        let rename = server
            .rename(
                serde_json::from_value(serde_json::json!({
                    "textDocument": {"uri": uri},
                    "position": offset_to_position(source, source.find("read()").unwrap()),
                    "newName": "load"
                }))
                .unwrap(),
            )
            .await
            .unwrap()
            .unwrap();
        let changes = rename.changes.unwrap();
        assert_eq!(changes[&dependency_uri].len(), 1);
        assert_eq!(changes[&uri].len(), 2);
        assert!(
            changes
                .values()
                .flatten()
                .all(|edit| edit.new_text == "load")
        );

        for (version, (suffix, label, import)) in [
            ("\nconst qualified = Array.ma", "map", None),
            ("\nconst piped = [1, 2] |> ma", "map", None),
            ("\nconst imported = rea", "read", Some("@demo/math")),
            ("\nconst foreign = ech", "echo", Some("@demo/foreign")),
        ]
        .into_iter()
        .enumerate()
        {
            let content = if import.is_some() {
                suffix.to_owned()
            } else {
                format!("{source}{suffix}")
            };
            server
                .edit_document(uri.clone(), content.as_str(), version as i32 + 2, false)
                .await;
            scheduling_diagnostic(&mut wire).await;
            let result = server
                .completion(
                    serde_json::from_value(serde_json::json!({
                        "textDocument": {"uri": uri},
                        "position": offset_to_position(&content, content.len())
                    }))
                    .unwrap(),
                )
                .await
                .unwrap()
                .unwrap();
            let CompletionResponse::Array(items) = result else {
                panic!("expected completions");
            };
            let item = items
                .iter()
                .find(|item| item.label == label)
                .unwrap_or_else(|| panic!("missing {label}: {items:?}"));
            if let Some(package) = import {
                let edits = item
                    .additional_text_edits
                    .as_ref()
                    .expect("auto-import edit");
                assert!(
                    edits.iter().any(|edit| {
                        edit.new_text == format!("import {{ {label} }} from \"{package}\"\n")
                    }),
                    "{item:?}"
                );
            }
        }
        transport.abort();
    }
}

#[tokio::test]
async fn editor_resolves_closed_constants_and_accessible_relative_pipe_imports() {
    use tower_lsp::LanguageServer;
    use tower_lsp::lsp_types::{CompletionResponse, GotoDefinitionResponse};

    let dir = tempfile::tempdir().unwrap();
    let app = dir.path().join("app");
    let lib = dir.path().join("lib");
    std::fs::create_dir_all(&app).unwrap();
    std::fs::create_dir_all(&lib).unwrap();
    let constants = lib.join("constants.tg");
    let constants_source = "export const answer = 42\nconst hidden = 1\n";
    std::fs::write(&constants, constants_source).unwrap();
    let uri = Url::from_file_path(app.join("main.tg")).unwrap();
    let source = "import { answer as value } from \"../lib/constants\"\nconst result = value\n";
    std::fs::write(uri.to_file_path().unwrap(), source).unwrap();
    let (server, mut wire, transport) = scheduling_server().await;
    server.edit_document(uri.clone(), source, 1, true).await;
    scheduling_diagnostic(&mut wire).await;
    assert!(
        !server
            .documents
            .read()
            .await
            .contains_key(&Url::from_file_path(&constants).unwrap())
    );
    let definition = server
        .goto_definition(
            serde_json::from_value(serde_json::json!({
                "textDocument": {"uri": uri},
                "position": offset_to_position(source, source.rfind("value").unwrap())
            }))
            .unwrap(),
        )
        .await
        .unwrap()
        .unwrap();
    let GotoDefinitionResponse::Scalar(location) = definition else {
        panic!("expected exported constant");
    };
    assert_eq!(location.uri, Url::from_file_path(&constants).unwrap());
    assert_eq!(location.range, offset_to_range(constants_source, 13, 19));

    let functions_uri = Url::from_file_path(lib.join("helpers.tg")).unwrap();
    let functions = concat!(
        "export fn takePublic(value: number): number { value }\n",
        "fn takePrivate(value: number): number { value }\n",
    );
    std::fs::write(functions_uri.to_file_path().unwrap(), functions).unwrap();
    server
        .edit_document(functions_uri.clone(), functions, 1, true)
        .await;
    scheduling_diagnostic(&mut wire).await;
    for (version, content) in ["const result = 1 |> take", "const result = take"]
        .into_iter()
        .enumerate()
    {
        server
            .edit_document(uri.clone(), content, version as i32 * 2 + 2, false)
            .await;
        scheduling_diagnostic(&mut wire).await;
        let response = server
            .completion(
                serde_json::from_value(serde_json::json!({
                    "textDocument": {"uri": uri},
                    "position": offset_to_position(content, content.len())
                }))
                .unwrap(),
            )
            .await
            .unwrap()
            .unwrap();
        let CompletionResponse::Array(items) = response else {
            panic!("expected completions");
        };
        assert!(
            !items.iter().any(|item| item.label == "takePrivate"),
            "{items:?}"
        );
        let public = items
            .iter()
            .find(|item| item.label == "takePublic")
            .expect("public function");
        let edits = public.additional_text_edits.as_ref().unwrap();
        assert_eq!(
            edits[0].new_text,
            "import { takePublic } from \"../lib/helpers.tg\"\n"
        );
        let repaired = format!(
            "{}{}",
            edits[0].new_text,
            content.replace("take", "takePublic")
        );
        let repaired = if version == 0 {
            repaired
        } else {
            format!("{repaired}(1)")
        };
        server
            .edit_document(
                uri.clone(),
                repaired.as_str(),
                version as i32 * 2 + 3,
                false,
            )
            .await;
        let publication = scheduling_diagnostic(&mut wire).await;
        assert!(
            !publication["diagnostics"]
                .as_array()
                .unwrap()
                .iter()
                .any(|d| d["severity"] == 1),
            "{publication}"
        );
    }
    transport.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn relative_auto_imports_reject_test_dependencies_and_unsafe_specifiers() {
    use tower_lsp::LanguageServer;
    use tower_lsp::lsp_types::CompletionResponse;

    let dir = tempfile::tempdir().unwrap();
    let (server, mut wire, transport) = scheduling_server().await;
    for (path, name) in [
        ("lib/helpers.tg", "takePublic"),
        ("tests/helpers.test.tg", "takeTest"),
        ("quote\"dir/helpers.tg", "takeQuote"),
        ("slash\\dir/helpers.tg", "takeSlash"),
        ("line\ndir/helpers.tg", "takeLine"),
        ("return\rdir/helpers.tg", "takeReturn"),
    ] {
        let path = dir.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let source = format!("export fn {name}(value: number): number {{ value }}\n");
        std::fs::write(&path, &source).unwrap();
        server
            .edit_document(Url::from_file_path(path).unwrap(), source.as_str(), 1, true)
            .await;
        scheduling_diagnostic(&mut wire).await;
    }
    for (path, allow_tests) in [("app/main.tg", false), ("app/main.test.tg", true)] {
        let path = dir.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let uri = Url::from_file_path(&path).unwrap();
        for (version, content) in ["const result = 1 |> take", "const result = take"]
            .into_iter()
            .enumerate()
        {
            std::fs::write(&path, content).unwrap();
            server
                .edit_document(uri.clone(), content, version as i32 + 1, version == 0)
                .await;
            scheduling_diagnostic(&mut wire).await;
            let response = server
                .completion(
                    serde_json::from_value(serde_json::json!({
                        "textDocument": {"uri": uri},
                        "position": offset_to_position(content, content.len())
                    }))
                    .unwrap(),
                )
                .await
                .unwrap()
                .unwrap();
            let CompletionResponse::Array(items) = response else {
                panic!("expected completions");
            };
            assert!(
                items.iter().any(|item| item.label == "takePublic"),
                "{items:?}"
            );
            assert_eq!(
                items.iter().any(|item| item.label == "takeTest"),
                allow_tests,
                "{items:?}"
            );
            for name in ["takeQuote", "takeSlash", "takeLine", "takeReturn"] {
                assert!(
                    !items.iter().any(|item| item.label == name),
                    "{name}: {items:?}"
                );
            }
        }
    }
    transport.abort();
}

#[tokio::test]
async fn rename_preserves_record_keys_and_shadowed_shorthand() {
    use tower_lsp::LanguageServer;

    let dir = tempfile::tempdir().unwrap();
    let uri = Url::from_file_path(dir.path().join("main.tg")).unwrap();
    let source = concat!(
        "const name = \"outer\"\n",
        "const record = { name, explicit: name, name2: name }\n",
        "fn shadow(name: string) { { name } }\n",
        "const result = record.name\n",
    );
    std::fs::write(uri.to_file_path().unwrap(), source).unwrap();
    let (server, mut wire, transport) = scheduling_server().await;
    server.edit_document(uri.clone(), source, 1, true).await;
    scheduling_diagnostic(&mut wire).await;
    for (offset, expected) in [
        (
            source.find("name =").unwrap(),
            concat!(
                "const renamed = \"outer\"\n",
                "const record = { name: renamed, explicit: renamed, name2: renamed }\n",
                "fn shadow(name: string) { { name } }\n",
                "const result = record.name\n",
            ),
        ),
        (
            source.find("name: string").unwrap(),
            concat!(
                "const name = \"outer\"\n",
                "const record = { name, explicit: name, name2: name }\n",
                "fn shadow(renamed: string) { { name: renamed } }\n",
                "const result = record.name\n",
            ),
        ),
    ] {
        let response = server
            .rename(
                serde_json::from_value(serde_json::json!({
                    "textDocument": {"uri": uri},
                    "position": offset_to_position(source, offset),
                    "newName": "renamed"
                }))
                .unwrap(),
            )
            .await
            .unwrap()
            .unwrap();
        let changes = response.changes.unwrap();
        let mut edited = source.to_owned();
        let mut edits = changes[&uri].clone();
        edits.sort_by_key(|edit| std::cmp::Reverse(edit.range.start));
        for edit in edits {
            let start = position_to_offset(source, edit.range.start);
            let end = position_to_offset(source, edit.range.end);
            edited.replace_range(start..end, &edit.new_text);
        }
        assert_eq!(edited, expected);
        let program = Parser::new(&edited).parse_program().unwrap();
        let analysed = analyse::analyse_parsed(program, ModuleInputs::default());
        assert!(
            !analysed
                .diagnostics
                .iter()
                .any(|d| d.severity == Severity::Error),
            "{:?}",
            analysed.diagnostics
        );
    }
    transport.abort();
}

#[tokio::test]
async fn rename_preserves_record_keys_through_import_aliases() {
    use tower_lsp::LanguageServer;

    let dir = tempfile::tempdir().unwrap();
    let producer_uri = Url::from_file_path(dir.path().join("producer.tg")).unwrap();
    let uri = Url::from_file_path(dir.path().join("main.tg")).unwrap();
    let producer = "export const name = \"value\"\n";
    let source = concat!(
        "import { name as local } from \"./producer\"\n",
        "const record = { local }\n",
        "const explicit = { local: local }\n",
    );
    std::fs::write(producer_uri.to_file_path().unwrap(), producer).unwrap();
    std::fs::write(uri.to_file_path().unwrap(), source).unwrap();
    let (server, mut wire, transport) = scheduling_server().await;
    server.edit_document(uri.clone(), source, 1, true).await;
    scheduling_diagnostic(&mut wire).await;
    let renamed = server
        .rename(
            serde_json::from_value(serde_json::json!({
                "textDocument": {"uri": uri},
                "position": offset_to_position(source, source.find("local").unwrap()),
                "newName": "renamed"
            }))
            .unwrap(),
        )
        .await
        .unwrap()
        .unwrap();
    let changes = renamed.changes.unwrap();
    assert!(!changes.contains_key(&producer_uri));
    let mut edited = source.to_owned();
    let mut edits = changes[&uri].clone();
    edits.sort_by_key(|edit| std::cmp::Reverse(edit.range.start));
    for edit in edits {
        let start = position_to_offset(source, edit.range.start);
        let end = position_to_offset(source, edit.range.end);
        edited.replace_range(start..end, &edit.new_text);
    }
    assert_eq!(
        edited,
        concat!(
            "import { name as renamed } from \"./producer\"\n",
            "const record = { local: renamed }\n",
            "const explicit = { local: renamed }\n",
        )
    );
    transport.abort();
}

#[tokio::test]
async fn rename_preserves_record_keys_inside_template_interpolations() {
    use tower_lsp::LanguageServer;

    let dir = tempfile::tempdir().unwrap();
    let uri = Url::from_file_path(dir.path().join("main.tg")).unwrap();
    let source = concat!(
        "const name = \"value\"\n",
        "const explicit = `${{ name: name }.name}`\n",
        "const shorthand = `${{ name }.name}`\n",
        "const nested = `${`${{ name: name }.name}:${{ name }.name}`}`\n",
    );
    std::fs::write(uri.to_file_path().unwrap(), source).unwrap();
    let (server, mut wire, transport) = scheduling_server().await;
    server.edit_document(uri.clone(), source, 1, true).await;
    let publication = scheduling_diagnostic(&mut wire).await;
    assert!(
        !publication["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["severity"] == 1),
        "{publication}"
    );
    let renamed = server
        .rename(
            serde_json::from_value(serde_json::json!({
                "textDocument": {"uri": uri},
                "position": offset_to_position(source, source.find("name").unwrap()),
                "newName": "renamed"
            }))
            .unwrap(),
        )
        .await
        .unwrap()
        .unwrap();
    let changes = renamed.changes.unwrap();
    let mut edited = source.to_owned();
    let mut edits = changes[&uri].clone();
    edits.sort_by_key(|edit| std::cmp::Reverse(edit.range.start));
    for edit in edits {
        let start = position_to_offset(source, edit.range.start);
        let end = position_to_offset(source, edit.range.end);
        edited.replace_range(start..end, &edit.new_text);
    }
    assert_eq!(
        edited,
        concat!(
            "const renamed = \"value\"\n",
            "const explicit = `${{ name: renamed }.name}`\n",
            "const shorthand = `${{ name: renamed }.name}`\n",
            "const nested = `${`${{ name: renamed }.name}:${{ name: renamed }.name}`}`\n",
        )
    );
    server.edit_document(uri, edited.as_str(), 2, false).await;
    let publication = scheduling_diagnostic(&mut wire).await;
    assert!(
        !publication["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["severity"] == 1),
        "{publication}"
    );
    transport.abort();
}

#[tokio::test]
async fn code_actions_reject_unpublished_dependency_inputs_and_pending_rechecks() {
    let (server, mut wire, transport) = scheduling_server().await;
    let (dir, _) = scheduling_project();
    let dependency_path = dir.path().join("dep.tg");
    let dependency_source = "export fn value(): number { 42 }";
    std::fs::write(&dependency_path, dependency_source).unwrap();
    let dependency = Url::from_file_path(&dependency_path).unwrap();
    let uri = Url::from_file_path(dir.path().join("main.tg")).unwrap();
    server.edit_document(dependency.clone(), dependency_source, 1, true).await;
    scheduling_diagnostic(&mut wire).await;
    server.edit_document(
        uri.clone(), "import { value } from \"./dep\"\nconst answer = value()\n", 1, true,
    ).await;
    scheduling_diagnostic(&mut wire).await;
    let params: tower_lsp::lsp_types::CodeActionParams = serde_json::from_value(serde_json::json!({
        "textDocument": { "uri": uri },
        "range": { "start": { "line": 1, "character": 0 }, "end": { "line": 1, "character": 0 } },
        "context": { "diagnostics": [], "only": ["refactor.rewrite"] }
    })).unwrap();
    assert!(server.handle_code_action(params.clone()).await.unwrap().is_some());
    // Model the accepted-input/publication gap without timing or sleeps.
    // The consumer and both published documents remain unchanged throughout.
    for changed_source in [false, true] {
        let original = {
            let mut inputs = server.inputs.lock().await;
            let original = inputs.open[&dependency].clone();
            if changed_source {
                let mut accepted = original.clone();
                accepted.source = "export fn value(): string { \"new\" }".into();
                accepted.version = 2;
                inputs.insert(dependency.clone(), accepted);
            } else {
                inputs.pending.entry(dependency.clone()).or_default();
            }
            original
        };
        assert!(server.handle_code_action(params.clone()).await.unwrap().is_none());
        let mut inputs = server.inputs.lock().await;
        inputs.insert(dependency.clone(), original);
        inputs.pending.remove(&dependency);
    }
    assert!(server.handle_code_action(params).await.unwrap().is_some());
    transport.abort();
}

#[tokio::test]
async fn code_actions_allow_unrelated_project_pending_inputs() {
    let (server, mut wire, transport) = scheduling_server().await;
    let (dir, _) = scheduling_project();
    let (other_dir, _) = scheduling_project();
    let uri = Url::from_file_path(dir.path().join("main.tg")).unwrap();
    let unrelated = Url::from_file_path(other_dir.path().join("other.tg")).unwrap();
    server.edit_document(unrelated.clone(), "const other = 1", 1, true).await;
    scheduling_diagnostic(&mut wire).await;
    for (version, source, kind) in [
        (1, "const answer = 42", "refactor.rewrite"),
        (2, "const answer: number = \"hello\"", "quickfix"),
    ] {
        server.edit_document(uri.clone(), source, version, version == 1).await;
        let publication = scheduling_diagnostic(&mut wire).await;
        let params: tower_lsp::lsp_types::CodeActionParams =
            serde_json::from_value(serde_json::json!({
                "textDocument": { "uri": uri },
                "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 32 } },
                "context": { "diagnostics": publication["diagnostics"], "only": [kind] }
            })).unwrap();
        {
            let mut inputs = server.inputs.lock().await;
            inputs.pending.entry(unrelated.clone()).or_default();
            let mut accepted = inputs.open[&unrelated].clone();
            accepted.source = format!("const other = {}", version + 1).into();
            accepted.version = version + 1;
            inputs.insert(unrelated.clone(), accepted);
        }
        let actions = server.handle_code_action(params).await.unwrap().unwrap();
        let expected = if kind == "quickfix" {
            "Change type to `\"hello\"`"
        } else {
            "Add inferred type annotation"
        };
        assert!(actions.iter().any(|action| matches!(
            action, tower_lsp::lsp_types::CodeActionOrCommand::CodeAction(action)
                if action.title == expected && action.edit.is_some()
        )));
        server.inputs.lock().await.pending.remove(&unrelated);
    }
    transport.abort();
}

#[tokio::test]
async fn lifecycle_reference_queue_rejects_changed_definition_before_scanning() {
    let (server, mut wire, transport) = scheduling_server().await;
    let (_directory, uri) = scheduling_project();
    server.edit_document(uri.clone(), "export const answer = 1", 1, true).await;
    scheduling_diagnostic(&mut wire).await;
    let permit = server.snapshot_worker.clone().acquire_owned().await.unwrap();
    let mut snapshot = Box::pin(server.reference_snapshot());
    std::future::poll_fn(|cx| {
        assert!(snapshot.as_mut().poll(cx).is_pending());
        std::task::Poll::Ready(())
    }).await;
    server.edit_document(uri.clone(), "\nexport const answer = 2", 2, false).await;
    drop(permit);
    assert!(snapshot.await.is_err());
    assert_eq!(server.snapshot_worker.available_permits(), 1);
    transport.abort();
}

#[tokio::test]
async fn lifecycle_unimported_provider_waits_without_blocking_other_roots() {
    let (server, mut wire, transport) = scheduling_server().await;
    let (directory, consumer) = scheduling_project();
    let provider = Url::from_file_path(directory.path().join("provider.tg")).unwrap();
    server.edit_document(consumer.clone(), "const value = 1", 1, true).await;
    scheduling_diagnostic(&mut wire).await;
    server.edit_document(provider.clone(), "export const before = 1", 1, true).await;
    scheduling_diagnostic(&mut wire).await;
    let project = server.inputs.lock().await.open[&provider].project.clone();
    let (reached, resume) = scheduling_pause(&project).await;
    let editing = {
        let server = server.clone();
        let provider = provider.clone();
        tokio::spawn(async move {
            server.edit_document(provider, "export const after = 2", 2, false).await;
        })
    };
    reached.await.unwrap();
    let mut waiting = Box::pin(server.await_completion_providers(&consumer));
    std::future::poll_fn(|cx| {
        assert!(waiting.as_mut().poll(cx).is_pending());
        std::task::Poll::Ready(())
    }).await;
    let (_unrelated_directory, unrelated) = scheduling_project();
    server.await_completion_providers(&unrelated).await;
    resume.send(()).unwrap();
    editing.await.unwrap();
    waiting.await;
    assert_eq!(server.documents.read().await[&provider].version, 2);
    transport.abort();
}

#[tokio::test]
async fn lifecycle_live_state_releases_trees_text_and_projects_after_close() {
    let (server, mut wire, transport) = scheduling_server().await;
    let (_directory, uri) = scheduling_project();
    for version in 1..=4 {
        server.edit_document(uri.clone(), "export const answer = 1", version, true).await;
        scheduling_diagnostic(&mut wire).await;
        let state = server.live_state(()).await.unwrap();
        assert_eq!(state["openDocuments"], 1);
        assert_eq!(state["publishedTrees"], 1);
        assert!(state["sourceBytes"].as_u64().unwrap() > 0);
        server.forget_document(&uri).await;
        scheduling_diagnostic(&mut wire).await;
        let state = server.live_state(()).await.unwrap();
        assert_eq!(state["openDocuments"], 0);
        assert_eq!(state["publishedTrees"], 0);
        assert_eq!(state["sourceBytes"], 0);
        assert_eq!(state["indexSymbols"], 0);
        assert_eq!(state["roots"], serde_json::json!([]));
        assert_eq!(state["analysisSnapshots"], 0);
    }
    transport.abort();
}

#[tokio::test]
async fn lifecycle_formatting_uses_latest_accepted_version_after_out_of_order_edit() {
    use tower_lsp::LanguageServer;
    let (server, mut wire, transport) = scheduling_server().await;
    let (_directory, uri) = scheduling_project();
    server.edit_document(uri.clone(), "const answer=1\n", 1, true).await;
    scheduling_diagnostic(&mut wire).await;
    server.edit_document(uri.clone(), "const answer=2\n", 3, false).await;
    scheduling_diagnostic(&mut wire).await;
    server.edit_document(uri.clone(), "const answer=0\n", 2, false).await;
    let edits = server.formatting(serde_json::from_value(serde_json::json!({
        "textDocument": {"uri": uri},
        "options": {"tabSize": 2, "insertSpaces": true}
    })).unwrap()).await.unwrap().unwrap();
    assert!(edits.iter().any(|edit| edit.new_text.contains("= 2")));
    assert!(!edits.iter().any(|edit| edit.new_text.contains("= 0")));
    transport.abort();
}

#[tokio::test]
async fn lifecycle_shutdown_cancels_pending_edits_and_releases_readers() {
    use tower_lsp::LanguageServer;
    let (server, mut wire, transport) = scheduling_server().await;
    let (_directory, uri) = scheduling_project();
    server.edit_document(uri.clone(), "const answer = 1", 1, true).await;
    scheduling_diagnostic(&mut wire).await;
    let project = server.inputs.lock().await.open[&uri].project.clone();
    let (reached, resume) = scheduling_pause(&project).await;
    let editing = {
        let server = server.clone();
        let uri = uri.clone();
        tokio::spawn(async move {
            server.edit_document(uri, "const answer = 2", 2, false).await;
        })
    };
    reached.await.unwrap();
    let mut reader = Box::pin(server.await_document(&uri));
    std::future::poll_fn(|cx| {
        assert!(reader.as_mut().poll(cx).is_pending());
        std::task::Poll::Ready(())
    }).await;
    server.shutdown().await.unwrap();
    reader.await;
    resume.send(()).unwrap();
    editing.await.unwrap();
    assert!(server.documents.read().await.is_empty());
    assert!(server.inputs.lock().await.in_flight.is_empty());
    transport.abort();
}

#[tokio::test]
async fn lifecycle_unrelated_json_write_does_not_fan_out_configured_root() {
    let (server, mut wire, transport) = scheduling_server().await;
    let (directory, uri) = scheduling_project();
    std::fs::write(directory.path().join("tangi.jsonc"),
        r#"{"environments":{"core":{"runtime":"es","types":[]}}}"#).unwrap();
    server.edit_document(uri, "const answer = 1", 1, true).await;
    scheduling_diagnostic(&mut wire).await;
    let projects = server.projects.lock().await.clone();
    let affected = server.watched_documents(&projects, vec![
        tower_lsp::lsp_types::FileEvent {
            uri: Url::from_file_path(directory.path().join("unrelated.json")).unwrap(),
            typ: tower_lsp::lsp_types::FileChangeType::CHANGED,
        }
    ]).await;
    assert!(affected.is_empty());
    assert!(server.inputs.lock().await.pending.is_empty());
    transport.abort();
}

#[tokio::test]
async fn review_nonlocal_reference_releases_documents_while_waiting_for_scan() {
    use tower_lsp::LanguageServer;
    let (server, mut wire, transport) = scheduling_server().await;
    let (_directory, uri) = scheduling_project();
    server.edit_document(uri.clone(), "export const answer = 1", 1, true).await;
    scheduling_diagnostic(&mut wire).await;
    let permit = server.snapshot_worker.clone().acquire_owned().await.unwrap();
    let mut references = Box::pin(server.references(serde_json::from_value(serde_json::json!({
        "textDocument": {"uri": uri}, "position": {"line": 0, "character": 14},
        "context": {"includeDeclaration": true}
    })).unwrap()));
    std::future::poll_fn(|cx| {
        assert!(references.as_mut().poll(cx).is_pending());
        std::task::Poll::Ready(())
    }).await;
    tokio::time::timeout(std::time::Duration::from_secs(2),
        server.edit_document(uri.clone(), "\nexport const answer = 2", 2, false))
        .await.expect("reference discovery retained the document read guard");
    drop(permit);
    assert!(references.await.is_err(), "changed source must cancel the old scan");
    assert_eq!(server.documents.read().await[&uri].version, 2);
    transport.abort();
}

#[tokio::test]
async fn review_deleted_tsconfig_invalidates_alias_diagnostics_and_recovers() {
    use tower_lsp::lsp_types::{FileChangeType, FileEvent};
    let (server, mut wire, transport) = scheduling_server().await;
    let (directory, uri) = scheduling_project();
    let config = directory.path().join("tsconfig.json");
    let contents = r#"{"compilerOptions":{"baseUrl":".","paths":{"@dep":["./dep.tg"]}}}"#;
    std::fs::write(&config, contents).unwrap();
    std::fs::write(directory.path().join("dep.tg"), "export const value = 42").unwrap();
    server.edit_document(uri.clone(),
        "import { value } from \"@dep\"\nexport const answer = value", 1, true).await;
    assert_eq!(scheduling_diagnostic(&mut wire).await["diagnostics"], serde_json::json!([]));
    std::fs::remove_file(&config).unwrap();
    let projects = server.projects.lock().await.clone();
    let affected = server.watched_documents(&projects, vec![FileEvent {
        uri: Url::from_file_path(&config).unwrap(), typ: FileChangeType::DELETED,
    }]).await;
    assert!(affected.contains(&uri), "deleted sole config disappeared from discovery");
    server.recheck(affected).await;
    assert!(!scheduling_diagnostic(&mut wire).await["diagnostics"].as_array().unwrap().is_empty());
    std::fs::write(&config, contents).unwrap();
    let affected = server.watched_documents(&projects, vec![FileEvent {
        uri: Url::from_file_path(&config).unwrap(), typ: FileChangeType::CREATED,
    }]).await;
    server.recheck(affected).await;
    assert_eq!(scheduling_diagnostic(&mut wire).await["diagnostics"], serde_json::json!([]));
    transport.abort();
}

#[tokio::test]
async fn review_loose_provider_rename_waits_for_current_auto_import_and_pipe() {
    use tower_lsp::LanguageServer;
    let (server, mut wire, transport) = scheduling_server().await;
    let directory = tempfile::tempdir().unwrap();
    let app = directory.path().join("app");
    let library = directory.path().join("library");
    std::fs::create_dir(&app).unwrap();
    std::fs::create_dir(&library).unwrap();
    let uri = Url::from_file_path(app.join("main.tg")).unwrap();
    let provider = Url::from_file_path(library.join("provider.tg")).unwrap();
    let original = "export fn takeOld(value: number): number { value }";
    std::fs::write(provider.to_file_path().unwrap(), original).unwrap();
    server.edit_document(provider.clone(), original, 1, true).await;
    scheduling_diagnostic(&mut wire).await;
    server.edit_document(uri.clone(), "const result = take", 1, true).await;
    scheduling_diagnostic(&mut wire).await;
    {
        let inputs = server.inputs.lock().await;
        assert_ne!(inputs.open[&uri].root, inputs.open[&provider].root);
    }
    let project = server.inputs.lock().await.open[&provider].project.clone();
    for (index, (source, name, previous)) in [
        ("const result = take", "takeRenamed", "takeOld"),
        ("const result = 1 |> take", "takeAgain", "takeRenamed"),
    ].into_iter().enumerate() {
        server.edit_document(uri.clone(), source, index as i32 + 2, false).await;
        scheduling_diagnostic(&mut wire).await;
        let (reached, resume) = scheduling_pause(&project).await;
        let editing = {
            let server = server.clone();
            let provider = provider.clone();
            tokio::spawn(async move {
                server.edit_document(provider,
                    format!("export fn {name}(value: number): number {{ value }}"),
                    index as i32 + 2, false).await;
            })
        };
        reached.await.unwrap();
        let mut completion = Box::pin(server.completion(serde_json::from_value(serde_json::json!({
            "textDocument": {"uri": uri}, "position": offset_to_position(source, source.len())
        })).unwrap()));
        std::future::poll_fn(|cx| {
            assert!(completion.as_mut().poll(cx).is_pending(),
                "completion did not wait for the loose provider");
            std::task::Poll::Ready(())
        }).await;
        resume.send(()).unwrap();
        editing.await.unwrap();
        let tower_lsp::lsp_types::CompletionResponse::Array(items) = completion.await.unwrap().unwrap() else {
            panic!("expected completion array");
        };
        assert!(items.iter().any(|item| item.label == name), "{items:?}");
        assert!(!items.iter().any(|item| item.label == previous), "{items:?}");
    }
    transport.abort();
}

#[tokio::test]
async fn review_completion_survives_unrelated_edits_and_discarded_disk_events() {
    use tower_lsp::LanguageServer;
    use tower_lsp::lsp_types::{FileChangeType, FileEvent};
    let (server, mut wire, transport) = scheduling_server().await;
    let (directory, uri) = scheduling_project();
    std::fs::write(directory.path().join("provider.tg"),
        "export fn takePublic(value: number): number { value }").unwrap();
    let source = "const result = take";
    server.edit_document(uri.clone(), source, 1, true).await;
    scheduling_diagnostic(&mut wire).await;
    let cache = server.inputs.lock().await.open[&uri].project.local_exports.clone();
    let locked = cache.lock().unwrap();
    let mut completion = Box::pin(server.completion(serde_json::from_value(serde_json::json!({
        "textDocument": {"uri": uri}, "position": offset_to_position(source, source.len())
    })).unwrap()));
    std::future::poll_fn(|cx| {
        assert!(completion.as_mut().poll(cx).is_pending());
        std::task::Poll::Ready(())
    }).await;
    let (_other_directory, other) = scheduling_project();
    server.edit_document(other, "const independent = 1", 1, true).await;
    let projects = server.projects.lock().await.clone();
    for name in ["unrelated.json", ".tangi/cache.json"] {
        let affected = server.watched_documents(&projects, vec![FileEvent {
            uri: Url::from_file_path(directory.path().join(name)).unwrap(),
            typ: FileChangeType::CHANGED,
        }]).await;
        assert!(affected.is_empty());
    }
    drop(locked);
    let tower_lsp::lsp_types::CompletionResponse::Array(items) = completion.await.unwrap().unwrap() else {
        panic!("expected completion array");
    };
    assert!(items.iter().any(|item| item.label == "takePublic"), "{items:?}");
    transport.abort();
}

#[tokio::test]
async fn review_rename_ignores_discarded_watcher_events_during_snapshot_wait() {
    use tower_lsp::LanguageServer;
    use tower_lsp::lsp_types::{FileChangeType, FileEvent};
    let (server, mut wire, transport) = scheduling_server().await;
    let (directory, uri) = scheduling_project();
    let dependency = directory.path().join("library.tg");
    std::fs::write(&dependency, "export fn read(): number { 42 }").unwrap();
    let source = "import { read } from \"./library\"\nexport const answer = read()";
    std::fs::write(uri.to_file_path().unwrap(), source).unwrap();
    server.edit_document(uri.clone(), source, 1, true).await;
    scheduling_diagnostic(&mut wire).await;
    let permit = server.snapshot_worker.clone().acquire_owned().await.unwrap();
    let mut rename = Box::pin(server.rename(serde_json::from_value(serde_json::json!({
        "textDocument": {"uri": uri},
        "position": offset_to_position(source, source.rfind("read").unwrap() + 1),
        "newName": "load"
    })).unwrap()));
    std::future::poll_fn(|cx| {
        assert!(rename.as_mut().poll(cx).is_pending());
        std::task::Poll::Ready(())
    }).await;
    let projects = server.projects.lock().await.clone();
    assert!(server.watched_documents(&projects, vec![FileEvent {
        uri: Url::from_file_path(directory.path().join(".tangi/cache.json")).unwrap(),
        typ: FileChangeType::CHANGED,
    }]).await.is_empty());
    drop(permit);
    let changes = rename.await.unwrap().unwrap().changes.unwrap();
    assert_eq!(changes[&Url::from_file_path(dependency).unwrap()].len(), 1);
    assert_eq!(changes[&uri].len(), 2);
    transport.abort();
}

#[tokio::test]
async fn review_local_completions_do_not_wait_for_unimported_provider() {
    use tower_lsp::LanguageServer;
    let (server, mut wire, transport) = scheduling_server().await;
    let (directory, uri) = scheduling_project();
    let provider = Url::from_file_path(directory.path().join("provider.tg")).unwrap();
    server.edit_document(provider.clone(), "export const sibling = 1", 1, true).await;
    scheduling_diagnostic(&mut wire).await;
    server.edit_document(uri.clone(), "Array.ma", 1, true).await;
    scheduling_diagnostic(&mut wire).await;
    let project = server.inputs.lock().await.open[&provider].project.clone();
    for (index, (source, expected)) in [
        ("Array.ma", "map"),
        ("struct Point { x: number }\nconst value: Point = { x: 1 }\nvalue.", "x"),
    ].into_iter().enumerate() {
        server.edit_document(uri.clone(), source, index as i32 + 2, false).await;
        scheduling_diagnostic(&mut wire).await;
        let (reached, resume) = scheduling_pause(&project).await;
        let editing = {
            let server = server.clone();
            let provider = provider.clone();
            tokio::spawn(async move {
                server.edit_document(provider, format!("export const sibling = {}", index + 2),
                    index as i32 + 2, false).await;
            })
        };
        reached.await.unwrap();
        let response = tokio::time::timeout(std::time::Duration::from_secs(2),
            server.completion(serde_json::from_value(serde_json::json!({
                "textDocument": {"uri": uri},
                "position": offset_to_position(source, source.len())
            })).unwrap())).await.expect("local completion waited for an unimported provider")
            .unwrap().unwrap();
        let tower_lsp::lsp_types::CompletionResponse::Array(items) = response else {
            panic!("expected completion array");
        };
        assert!(items.iter().any(|item| item.label == expected), "{items:?}");
        resume.send(()).unwrap();
        editing.await.unwrap();
        scheduling_diagnostic(&mut wire).await;
    }
    transport.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn callable_protocol_completions_use_tsrs_function_members() {
    use tower_lsp::LanguageServer;
    use tower_lsp::lsp_types::CompletionResponse;

    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("package.json"), "{}").unwrap();
    std::fs::write(
        dir.path().join("foreign.d.ts"),
        "export declare function foreign(value: number): string;\n",
    ).unwrap();
    let path = dir.path().join("main.tg");
    let uri = Url::from_file_path(&path).unwrap();
    let (server, mut wire, transport) = scheduling_server().await;
    for (version, source) in [
        "fn operation(value: number): string { \"ok\" }\noperation.",
        "import { foreign } from \"./foreign\"\nforeign.",
        "fn inspect(operation: (number) -> string) { operation.call }",
    ].into_iter().enumerate() {
        std::fs::write(&path, source).unwrap();
        server.edit_document(uri.clone(), source, version as i32 + 1, version == 0).await;
        scheduling_diagnostic(&mut wire).await;
        let offset = source.rfind('.').unwrap() + 1;
        let response = server.completion(serde_json::from_value(serde_json::json!({
            "textDocument": {"uri": uri},
            "position": offset_to_position(source, offset)
        })).unwrap()).await.unwrap().unwrap();
        let CompletionResponse::Array(items) = response else {
            panic!("expected completion array");
        };
        for name in ["call", "apply", "bind"] {
            let item = items.iter().find(|item| item.label == name)
                .unwrap_or_else(|| panic!("missing {name}: {items:?}"));
            let detail = item.detail.as_deref().unwrap_or_default();
            assert!(detail.contains("this"), "{name}: {detail}");
        }
    }
    transport.abort();
}
