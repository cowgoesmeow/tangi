use super::format;

#[test]
fn private_storage_r1_control_preserves_the_checked_program() {
    let source = "#[class]\nexport struct Counter { private values: Array<number> = [] }\nimpl Counter { export fn size(self): number { self.values.length } }\n";
    let formatted = super::format_with_error(source).expect("R1 private storage control");
    assert!(
        formatted.contains("private values: Array<number> = []"),
        "{formatted}"
    );
    let before = crate::parser::Parser::parse(source).unwrap();
    let after = crate::parser::Parser::parse(&formatted).unwrap();
    assert_eq!(
        super::normalized_program(&before, source),
        super::normalized_program(&after, &formatted)
    );
    for program in [&before, &after] {
        let diagnostics = crate::checker::Checker::new().check(program);
        assert!(
            !diagnostics
                .iter()
                .any(|d| d.severity == crate::diagnostic::Severity::Error),
            "{diagnostics:?}"
        );
    }
    assert_eq!(format(&formatted).as_deref(), Some(formatted.as_str()));
}

#[test]
fn contextual_field_modifiers_and_names_roundtrip() {
    for field in [
        "private values: Array<number> = []",
        "private readonly values: Array<number> = []",
        "readonly private values: Array<number> = []",
        "private: number = 1",
        "readonly: number = 1",
        "private readonly: number = 1",
        "readonly private: number = 1",
    ] {
        let source = format!("#[class]struct Storage{{{field}}}");
        let formatted = super::format_with_error(&source).expect(&source);
        assert!(formatted.contains(field), "{formatted}");
        assert_eq!(format(&formatted).as_deref(), Some(formatted.as_str()));
    }
}

#[test]
fn type_test_generated_bindings_roundtrip_after_source_offsets_change() {
    for expression in [
        "match value { is string -> true, _ -> false }",
        "match value { is string when ready -> true, _ -> false }",
        "match value { is string -> match other { is number -> true, _ -> false }, _ -> false }",
        "match value { is string | number -> true, _ -> false }",
    ] {
        let source = format!(
            "fn lead():boolean{{true}}\nfn classify(value:unknown,other:unknown,ready:boolean):boolean{{{expression}}}\n"
        );
        let formatted = super::format_with_error(&source).expect(&source);
        assert_ne!(formatted, source);
        let before = crate::parser::Parser::parse(&source).unwrap();
        let after = crate::parser::Parser::parse(&formatted).unwrap();
        assert_eq!(
            super::normalized_program(&before, &source),
            super::normalized_program(&after, &formatted)
        );
        assert_eq!(format(&formatted).as_deref(), Some(formatted.as_str()));
    }
}

#[test]
fn normalizing_generated_type_test_names_keeps_types_guards_and_identifiers_significant() {
    let source = "fn classify(value:unknown,ready:boolean):boolean{match value{is string when ready->true,_->false}}";
    let before = crate::parser::Parser::parse(source).unwrap();
    for changed in [
        source.replace("is string", "is number"),
        source.replace("when ready", "when false"),
        source.replace("ready->true", "ready->false"),
        source.replace("match value", "match other"),
    ] {
        assert!(
            matches!(
                super::verify_structure(&before, source, &changed),
                Err(super::FormatError::UnsafeStructure { .. })
            ),
            "{changed}"
        );
    }
    let source = "const text=\"$is37\"\nfn classify(value:unknown):boolean{match value{is string->true,_->false}}";
    let before = crate::parser::Parser::parse(source).unwrap();
    assert!(matches!(
        super::verify_structure(&before, source, &source.replace("$is37", "$is38")),
        Err(super::FormatError::UnsafeStructure { .. })
    ));
    let source = "fn classify(value:unknown):boolean{match value{is string->true,_->false}}";
    let before = crate::parser::Parser::parse(source).unwrap();
    let invented = source.replace("is string", "$type_test when $type_test is string");
    assert!(matches!(
        super::verify_structure(&before, source, &invented),
        Err(super::FormatError::UnsafeStructure { .. })
    ));
}

#[test]
fn generated_binding_collisions_with_source_references_are_not_erased() {
    let prefix = "fn classify(value:unknown):unknown{match value{";
    let start = prefix.len();
    let source = format!("{prefix}is string->$is{start},_->false}}}}");
    let before = crate::parser::Parser::parse(&source).unwrap();
    // Moving the type test changes its generated name, and hence capture of
    // the source-written dollar identifier. Refuse rather than mask that.
    let changed = format!(" {source}");
    assert!(matches!(
        super::verify_structure(&before, &source, &changed),
        Err(super::FormatError::UnsafeStructure { .. })
    ));
}

#[test]
fn source_type_test_lookalike_bindings_are_not_generated_identities() {
    let prefix = "fn classify(value:unknown):boolean{match value{";
    let start = prefix.len();
    let source = format!("{prefix}$is{start} when $is{start} is string->true,_->false}}}}");
    let shifted = start + 1;
    let changed = format!("{prefix} $is{shifted} when $is{shifted} is string->true,_->false}}}}");
    let before = crate::parser::Parser::parse(&source).unwrap();
    assert!(matches!(
        super::verify_structure(&before, &source, &changed),
        Err(super::FormatError::UnsafeStructure { .. })
    ));
}

#[test]
fn projection_identity_normalization_keeps_nested_binding_scopes() {
    use crate::parser::ast::{ExprKind, PatternKind};
    let source = "input |> send(_.name, (other |> send(_.name)))";
    let before = crate::parser::Parser::parse(source).unwrap();
    let mut shifted = before.clone();
    for item in &mut shifted.items {
        crate::walk::walk_item_mut(item, &mut |expr| {
            let rename = |name: &mut String| {
                if let Some(id) = name
                    .strip_prefix("$pipe")
                    .and_then(|id| id.parse::<u32>().ok())
                {
                    *name = format!("$pipe{}", id + 100);
                }
            };
            expr.id.0 += 100;
            match &mut expr.kind {
                ExprKind::Identifier(name) => rename(name),
                ExprKind::Match { arms, .. } => {
                    for arm in arms {
                        if let PatternKind::Binding(name) = &mut arm.pattern.kind {
                            rename(name);
                        }
                    }
                }
                _ => {}
            }
        });
    }
    assert_eq!(
        super::normalized_program(&before, source),
        super::normalized_program(&shifted, source)
    );
}

#[test]
fn exception_and_projection_generated_identities_roundtrip_without_erasing_source_names() {
    for expression in [
        "try { operation() } catch (error: Error) { false } catch { true }",
        "try { operation() } catch (error: Error) { false }",
        "try { operation() } catch (error: Error) { false } catch /* ignored */ { true }",
        "input |> send(_.name, (other |> send(_.name)))",
        "try { operation() } catch ($caught0: Error) { consume($caught0) } catch { false }",
    ] {
        let source = format!("fn lead():boolean{{true}}\nfn run(){{{expression}}}\n");
        let formatted = super::format_with_error(&source).expect(&source);
        let before = crate::parser::Parser::parse(&source).unwrap();
        super::verify_structure(&before, &source, &formatted).unwrap();
        assert_eq!(format(&formatted).as_deref(), Some(formatted.as_str()));
    }
    let source = "input |> send(_.name, (other |> send(_.name)))";
    let before = crate::parser::Parser::parse(source).unwrap();
    assert!(matches!(
        super::verify_structure(&before, source, &source.replace("_.name)))", "_.email)))")),
        Err(super::FormatError::UnsafeStructure { .. })
    ));
    let source = "try { operation() } catch (error: Error) { false } catch { true }";
    let before = crate::parser::Parser::parse(source).unwrap();
    let invented = source.replace("catch { true }", "catch ($ignored) { true }");
    assert!(matches!(
        super::verify_structure(&before, source, &invented),
        Err(super::FormatError::UnsafeStructure { .. })
    ));
}

#[test]
fn normalized_guard_rejects_program_changes_and_new_parse_errors() {
    for (source, changed) in [
        (
            "#[class]struct Box { private values: Array<number> = [] }",
            "#[class]struct Box { private: Array<number> = [] }",
        ),
        (
            "#[class]struct Box { private values: Array<number> = [] }",
            "#[class]struct Box { values: Array<number> = [] }",
        ),
        (
            "struct Box { readonly value: number }",
            "struct Box { value: number }",
        ),
        (
            "#[class]struct Box { value: number = 1 }",
            "#[class]struct Box { value: number = 2 }",
        ),
        (
            "#[class]struct Box { value: number = 1 }",
            "struct Box { value: number = 1 }",
        ),
        ("export const value = 1", "const value = 1"),
        ("const value = (1 + 2) * 3", "const value = 1 + 2 * 3"),
        (
            "const value = (service?.run).call(service)",
            "const value = service?.run.call(service)",
        ),
        ("const value = 1", "const value = ("),
        (
            "const value = { id: 1, span: 2 }",
            "const value = { id: 2, span: 1 }",
        ),
    ] {
        let before = crate::parser::Parser::parse(source).expect(source);
        assert!(
            matches!(
                super::verify_structure(&before, source, changed),
                Err(super::FormatError::UnsafeStructure { .. })
            ),
            "{source} -> {changed}"
        );
    }
}

#[test]
fn normalized_guard_accepts_trivia_and_optional_commas_without_losing_grouping() {
    let source = "const x = [(1 + 2), 3]";
    let before = crate::parser::Parser::parse(source).unwrap();
    super::verify_structure(&before, source, "\nconst x = [(1 + 2), 3,]\n").unwrap();
}

#[test]
fn generated_syntax_combinations_preserve_programs_and_are_idempotent() {
    // A deterministic product generator keeps every failing input reproducible
    // and exercises combinations, not just isolated printer branches.
    for visibility in ["", "export "] {
        for modifier in ["", "private ", "readonly ", "private readonly "] {
            for value in ["[]", "[1,2]", "[1 + 2,(3 + 4) * 5]"] {
                for gap in [" ", "\n"] {
                    let source = format!(
                        "// storage directive\n#[class]{gap}{visibility}struct Store{{{modifier}values:Array<number> = {value}}}\n\
                         fn read(value:number=1):number{{(value + 2) * 3}}\n"
                    );
                    let formatted = super::format_with_error(&source).expect(&source);
                    let before = crate::parser::Parser::parse(&source).unwrap();
                    let after = crate::parser::Parser::parse(&formatted).unwrap();
                    assert_eq!(
                        super::normalized_program(&before, &source),
                        super::normalized_program(&after, &formatted),
                        "{source}"
                    );
                    assert!(
                        formatted.starts_with("// storage directive\n"),
                        "{formatted}"
                    );
                    assert_eq!(
                        format(&formatted).as_deref(),
                        Some(formatted.as_str()),
                        "{source}"
                    );
                }
            }
        }
    }
}

#[test]
fn malformed_lowered_syntax_is_never_formatted() {
    assert!(matches!(
        super::format_with_error("const text = `${1 +}`\n"),
        Err(super::FormatError::Parse(_))
    ));
}

#[test]
fn span_shaped_user_properties_are_not_metadata() {
    let source = "const point = { start: 1, end: 2, line: 3, column: 4 }";
    let before = crate::parser::Parser::parse(source).unwrap();
    assert!(matches!(
        super::verify_structure(
            &before,
            source,
            "const point = { start: 2, end: 2, line: 3, column: 4 }"
        ),
        Err(super::FormatError::UnsafeStructure { .. })
    ));
    let formatted = format("fn change():number{const x=1\nx=2\nx}").unwrap();
    assert_eq!(format(&formatted).as_deref(), Some(formatted.as_str()));
}

#[test]
fn generated_release_syntax_roundtrips_with_comments_and_whitespace() {
    let constructs = [
        "#[class(Error)]export struct Fault{readonly code:string,details:Option<string>}\n\
         impl Fault{fn constructor(self.code,message:string,self.details=None){super(message)}}",
        "trait Repository{fn transaction<T>(self,op:(Transaction)->Promise<T>):Promise<T>;\
         fn recent(self,limit:Option<number> = None):Promise<Array<User>>;}",
        "type Combined<T> = (T&{id:string})|null\n\
         type Update=Option<{value:string|null}>",
        "const value=service?.run?.(arg())\n\
         const bound=service.run.bind(service)\n\
         const called=service.run.call(service,1)\n\
         const applied=service.run.apply(service,[1])",
        "fn spin():number{const n=0\nwhile n<2{n=n+1\ncontinue}\n\
         loop{if n>1{break n}else{continue}}}",
        "#[satisfies(ReadonlyArray<PathDefinition>)]export const paths=readonly[\
         {name:\"home\",path:\"/\"},{name:\"settings\",path:\"/settings\"}]\n\
         type Name=PathDefinition[\"name\"]",
        "fn dispatch(value:\"text\"):number;\nfn dispatch(value:\"count\"):string;\n\
         fn dispatch(value){match value{\"text\"->1,_->\"number\"}}",
        "const merged={..first,tag:\"changed\",..second}\n\
         const result=match item{{members}->members,{subteams}->subteams}",
        "fn delegate<Args:Array<unknown>,T>(op:(...Args)->Promise<T>):(...Args)->Promise<T>{op}",
        "const result=StandardSchema.validate(schema,raw)|>await\n\
         const keys=Type.keys<Settings>()",
        "struct Operations{run:<T>((Transaction)->Promise<T>)->Promise<T>}\n\
         fn identity<T:HasId=User>(value:T):T{value}",
        "fn preserve(promise:Promise<number>):Promise<number>{try{promise}finally{cleanup()}}\n\
         const joined=Promise.props({user:fetchUser(),roles:fetchRoles()})\nconst empty={}",
    ];
    for construct in constructs {
        for prefix in [
            "",
            "// @preserve source directive\n",
            "/* source boundary */\n",
        ] {
            let source = format!("{prefix}{construct}\n");
            let formatted = super::format_with_error(&source).expect(&source);
            let before = crate::parser::Parser::parse(&source).unwrap();
            let after = crate::parser::Parser::parse(&formatted).unwrap();
            assert_eq!(
                super::normalized_program(&before, &source),
                super::normalized_program(&after, &formatted),
                "{source}"
            );
            assert!(formatted.starts_with(prefix), "{formatted}");
            assert_eq!(
                format(&formatted).as_deref(),
                Some(formatted.as_str()),
                "{source}"
            );
        }
    }
}

fn assert_fmt(input: &str, expected: &str) {
    let result = format(input).expect("format should succeed (no parse errors)");
    assert_eq!(
        result.trim(),
        expected.trim(),
        "\n--- input ---\n{input}\n--- got ---\n{result}\n--- expected ---\n{expected}"
    );
}

#[test]
fn attributes_keep_visibility_and_field_ownership() {
    assert_fmt(
        "#[derive(Eq,Patch)]export struct User{#[sensitive] token:string,}",
        "#[derive(Eq, Patch)]\nexport struct User {\n    #[sensitive] token: string,\n}",
    );
    assert_fmt(
        "#[validate(check,code:\"invalid\")]brand Id=string",
        "#[validate(check, code: \"invalid\")]\nbrand Id = string",
    );
}

#[test]
fn correctness_syntax_formats_and_roundtrips() {
    for (input, expected) in [
        (
            "fn keep(x:boolean):boolean requires x ensures x implies result invariant x {x}",
            "fn keep(x: boolean): boolean requires x ensures x implies result invariant x {\n    x\n}",
        ),
        (
            "property \"identity\"(x:boolean,){assert x implies x}",
            "property \"identity\" (x: boolean) {\n    assert x implies x\n}",
        ),
    ] {
        assert_fmt(input, expected);
        let formatted = format(input).expect("correctness syntax formats");
        assert_eq!(format(&formatted).as_deref(), Some(formatted.as_str()));
    }
}

#[test]
fn correctness_words_remain_contextual_identifiers() {
    let source = "const implies=true\nconst property=implies\nfn ensures(requires:boolean):boolean{requires}";
    let formatted = format(source).expect("contextual names remain valid");
    assert!(formatted.contains("const implies = true"));
    assert!(formatted.contains("const property = implies"));
    assert!(formatted.contains("fn ensures(requires: boolean): boolean"));
    assert_eq!(format(&formatted).as_deref(), Some(formatted.as_str()));
    assert_fmt("implies implies implies", "implies implies implies");
}

#[test]
fn malformed_correctness_syntax_is_not_formatted() {
    for input in [
        "fn bad(): boolean ensures { true }",
        "property \"missing type\" (x) { assert x }",
        "property \"missing parameters\" { assert true }",
        "fn bad(): boolean requires true, ensures true { true }",
    ] {
        assert!(format(input).is_none(), "{input}");
    }
}

#[test]
fn record_destructuring_function_parameters_preserve_aliases() {
    for (input, expected) in [
        (
            "fn greet({name:display,age}:{name:string,age:number}):string{display}",
            "fn greet({ name: display, age }: { name: string, age: number }): string {\n    display\n}",
        ),
        (
            "const greet=({name:display,age}:{name:string,age:number})=>display",
            "const greet = ({ name: display, age }: { name: string, age: number }) => display",
        ),
    ] {
        assert_fmt(input, expected);
        let formatted = format(input).expect("record parameter formats");
        assert_eq!(format(&formatted).as_deref(), Some(formatted.as_str()));
    }
}

#[test]
fn returned_operations_get_separate_lines_even_when_they_fit() {
    let source = "fn actions() { { load: () => 1, save: () => 2 } }";
    let formatted = format(source).expect("record of operations");
    assert!(
        formatted
            .lines()
            .any(|line| line.trim() == "load: () => 1,"),
        "{formatted}"
    );
    assert!(
        formatted
            .lines()
            .any(|line| line.trim() == "save: () => 2,"),
        "{formatted}"
    );
    assert_eq!(format(&formatted).as_ref(), Some(&formatted));
}

#[test]
fn quoted_object_keys_preserve_spelling_and_roundtrip() {
    let source = r#"const headers={"Content-Type":"application/json","escaped\"key":42}"#;
    let expected = r#"const headers = { "Content-Type": "application/json", "escaped\"key": 42 }"#;
    assert_fmt(source, expected);
    let formatted = format(source).expect("quoted keys format");
    assert_eq!(format(&formatted).as_deref(), Some(formatted.as_str()));
}

#[test]
fn nullable_types_and_null_patterns_format_and_roundtrip() {
    assert_fmt("const x=null", "const x = null");
    assert_fmt(
        "type Maybe<T> =Array<T|null>|null",
        "type Maybe<T> = Array<T | null> | null",
    );
    assert_fmt(
        "type Maybe={value:string|null}|null",
        "type Maybe = { value: string | null } | null",
    );
    assert_fmt(
        "type Callback=((string|null)->number|null)|null",
        "type Callback = ((string | null) -> number | null) | null",
    );
    assert_fmt(
        "match x{null->null,_ -> 1}",
        "match x {\n    null -> null,\n    _ -> 1,\n}",
    );
    let source = "type Nested = Array<(string | null, number)> | null";
    let formatted = format(source).expect("nullable type formats");
    assert_eq!(format(&formatted).as_deref(), Some(formatted.as_str()));
}

#[test]
fn nullable_records_retain_spreads_and_intersection_groups() {
    for (input, expected) in [
        (
            "type Row={...Base,extra:string}|null",
            "type Row = { ...Base, extra: string } | null",
        ),
        ("type Row={...Base}|null", "type Row = { ...Base } | null"),
        ("type Empty={}|null", "type Empty = {} | null"),
        ("type Both=(A|null)&B", "type Both = (A | null) & B"),
        ("type Both=A&(B|null)", "type Both = A & (B | null)"),
        ("type Both=(A&B)|null", "type Both = (A & B) | null"),
        (
            "type Both=(A,B)&{key:string}",
            "type Both = (A, B) & { key: string }",
        ),
    ] {
        assert_fmt(input, expected);
        let formatted = format(input).expect("type formats");
        assert_eq!(format(&formatted).as_deref(), Some(formatted.as_str()));
    }
}

#[test]
fn null_property_names_format_without_becoming_bindings() {
    assert_fmt("const x={null:null}", "const x = { null: null }");
    assert_fmt("record.null", "record.null");
    assert_fmt("inspect(null:null)", "inspect(null: null)");
    assert_fmt(
        "import{null as nil}from\"values\"",
        "import { null as nil } from \"values\"",
    );
}

#[test]
fn formats_new_function_forms_without_changing_function_values() {
    let source = "export async fn identity<T>(x:T):T{let result=x\nresult=x\nconst callback:(T)->T=(value)=>value\ncallback(result)}";
    let formatted = format(source).expect("new function syntax should format");
    assert!(formatted.contains("export async fn identity<T>(x: T): T {"));
    assert!(formatted.contains("let result = x"));
    assert!(formatted.contains("result = x"));
    assert!(formatted.contains("const callback: (T) -> T = (value) => value"));
    assert_eq!(format(&formatted).as_deref(), Some(formatted.as_str()));
    assert_fmt(
        "trait Mapper{fn map<T>(self,x:T):T}",
        "trait Mapper {\n    fn map<T>(self, x: T): T\n}",
    );
}

#[test]
fn file_of_comments_starts_on_the_first_line() {
    let source = "// notice\n\n/* license */\n";
    assert_eq!(format(source).as_deref(), Some(source));
}

#[test]
fn comments_stay_in_their_container_and_on_their_line() {
    for input in [
        "// heading\n\nconst a = 1",
        "const a = 1 // count\n\nconst b = 2 /* last */",
        "fn f() {\n    const x = 1 /* count */\n\n    x // result\n}",
        "fn f(\n    // count\n    n: number, // value\n) {\n    n\n}",
        "const xs = [1]\n\nconst r = xs |> Array.map((x) => {\n    // keep me\n    x\n})",
        "match n {\n    // first\n    1 -> 2, // small\n    _ -> 0,\n    // end\n}",
        "struct U {\n    // first\n    id: string,\n    // end\n}",
        "const xs = [\n    // first\n    1,\n    // end\n]",
        "const pair = (\n    1,\n    // second\n    2,\n)",
        "const u = U {\n    // first\n    id: 1,\n    // end\n}",
        "const r = g(\n    // first\n    1, // count\n)",
        "trait Display {\n    // signature\n    fn display(self): string\n}",
        "impl Display for U {\n    // implementation\n    fn display(self) {\n        self.id\n    }\n}",
        "impl U {\n    // method\n    fn name(self) {\n        self.id\n    }\n}",
        "<Box\n    // attribute\n    id=\"x\"\n />",
        "import {\n    // member\n    thing,\n} from \"./things\"",
        "enum R {\n    Home,\n    // away\n    Away,\n}",
        "#[opaque]\nexport enum Choice<T> {\n    // first\n    Some(T),\n    None,\n    // end\n}",
        "enum Entry {\n    Record {\n        // field\n        value: string,\n    },\n    // end\n}",
        "const x = data\n    // map\n    |> process",
        "type Values = Array<\n    // element\n    string,\n>",
        "type Mapper = (\n    // input\n    number,\n) -> string",
    ] {
        assert_fmt(input, input);
        assert_idempotent(input);
    }
}

#[test]
fn formats_test_assert_collect_and_object_bodies() {
    assert_fmt(
        "test \"addition\" {\n      assert add(1,2)==3\n   assert add(-1,1)==0\n}",
        "test \"addition\" {\n    assert add(1, 2) == 3\n    assert add(-1, 1) == 0\n}",
    );
    assert_fmt(
        "fn f() {\n  collect {\n    const n=a |> vn?\n    n\n  }\n}",
        "fn f() {\n    collect {\n        const n = a |> vn?\n\n        n\n    }\n}",
    );
    assert_fmt(
        "const r=g(\"a\",{\n        x: 1,\n          y: 2,\n})",
        "const r = g(\"a\", { x: 1, y: 2 })",
    );
}

#[test]
fn fixture_formatting_is_stable_and_independent_of_indentation() {
    let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let mut dirs = vec![fixtures];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                dirs.push(path);
                continue;
            }
            if path.extension().is_none_or(|ext| ext != "tg") {
                continue;
            }
            let source = std::fs::read_to_string(&path).unwrap();
            let Some(output) = format(&source) else {
                let tokens = crate::lexer::Lexer::new(&source).tokenize_with_trivia();
                assert!(
                    path.starts_with(
                        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                            .join("tests/fixtures/errors")
                    ) && !crate::cst::CstParser::new(&source, tokens)
                        .parse()
                        .errors
                        .is_empty(),
                    "{} did not format",
                    path.display()
                );
                continue;
            };
            assert_eq!(
                format(&output).as_ref(),
                Some(&output),
                "{}",
                path.display()
            );
            // Re-indent code, never the contents of multiline tokens.
            let mut indented = String::from("        ");
            for token in crate::lexer::Lexer::new(&output).tokenize_with_trivia() {
                let text = &output[token.span.start..token.span.end];
                if token.kind == crate::lexer::token::TokenKind::Whitespace {
                    indented.push_str(&text.replace('\n', "\n        "));
                } else {
                    indented.push_str(text);
                }
            }
            assert_eq!(
                format(&indented).as_ref(),
                Some(&output),
                "{}",
                path.display()
            );
        }
    }
}

#[test]
fn indexed_expressions_preserve_token_and_node_operands() {
    for (source, expected) in [
        ("acc [ 0 ]", "acc[0]"),
        ("acc [ key ]", "acc[key]"),
        ("acc [ key+1 ]", "acc[key + 1]"),
        ("acc [ index() ]", "acc[index()]"),
        ("load() [ 0 ]", "load()[0]"),
        ("record.values [ index ]", "record.values[index]"),
        ("matrix [ row ] [ col ]", "matrix[row][col]"),
        ("[10,20] [ index ]", "[10, 20][index]"),
        ("(10,20) [ 0 ]", "(10, 20)[0]"),
        (
            "(items |> choose) [ index+1 ]",
            "(items |> choose)[index + 1]",
        ),
        ("load() [ index() ].value", "load()[index()].value"),
    ] {
        assert_fmt(source, expected);
        assert_idempotent(source);
    }
}

#[test]
fn indexed_reducer_operands_survive_formatting() {
    let source = r#"
struct Item { price: number, quantity: number }
export fn totals(items: Array<Item>) {
    items |> Array.reduce((acc, item) => (
        acc[0] + item.price * item.quantity,
        acc[1] + item.quantity,
    ), (0, 0))
}
"#;
    let formatted = format(source).expect("cart reducer should format");
    let program = crate::parser::Parser::new(&formatted)
        .parse_program()
        .expect("formatted reducer should parse");
    let diagnostics = crate::checker::Checker::new().check(&program);
    assert!(
        diagnostics
            .iter()
            .all(|d| d.severity != crate::diagnostic::Severity::Error),
        "{formatted}\n{diagnostics:?}"
    );
    assert_idempotent(&formatted);
}

// ── Literals & Declarations ─────────────────────────────────

#[test]
fn format_const() {
    assert_fmt("const   x   =   42", "const x = 42");
}

#[test]
fn format_parse_preserves_direct_arguments_and_pipe_shorthand() {
    for value in ["input", "42", r#""text""#, "input.value", "read()"] {
        let source = format!("const parsed = parse<string>({value})");
        assert_fmt(&source, &source);
    }
    let pipe = "const parsed = input |> parse<string>";
    assert_fmt(pipe, pipe);
}

#[test]
fn format_const_typed() {
    assert_fmt("const x:number = 42", "const x: number = 42");
}

#[test]
fn format_function() {
    assert_fmt(
        "fn add( a:number,b:number ): number {a+b}",
        "fn add(a: number, b: number): number {\n    a + b\n}",
    );
}

#[test]
fn format_import() {
    assert_fmt(
        r#"import {useState,useEffect} from "react""#,
        r#"import { useState, useEffect } from "react""#,
    );
}

#[test]
fn format_export() {
    assert_fmt(
        "export fn add(a:number,b:number): number {a+b}",
        "export fn add(a: number, b: number): number {\n    a + b\n}",
    );
}

// ── Types ───────────────────────────────────────────────────

#[test]
fn format_type_record() {
    assert_fmt(
        "struct User {id:string,name:string}",
        "struct User {\n    id: string,\n    name: string,\n}",
    );
}

#[test]
fn format_short_enum_stays_on_one_line() {
    assert_fmt(
        "enum Route{Home,Profile{id:string},NotFound,}",
        "enum Route { Home, Profile { id: string }, NotFound }",
    );
}

#[test]
fn format_single_variant_newtype_stays_on_one_line() {
    assert_fmt(
        "export enum SnippetCode{SnippetCode(string),}",
        "export enum SnippetCode { SnippetCode(string) }",
    );
}

#[test]
fn format_enum_like_union_stays_on_one_line() {
    assert_fmt(
        "export enum ExpiryOption{ONE_HOUR,ONE_DAY,ONE_WEEK}",
        "export enum ExpiryOption { ONE_HOUR, ONE_DAY, ONE_WEEK }",
    );
}

#[test]
fn format_long_enum_splits_to_one_variant_per_line() {
    assert_fmt(
        "enum Shape { Circle(number), Rectangle(number, number), Triangle(number, number, number), Trapezoid(number, number, number, number) }",
        "enum Shape {\n    Circle(number),\n    Rectangle(number, number),\n    Triangle(number, number, number),\n    Trapezoid(number, number, number, number),\n}",
    );
}

#[test]
fn format_short_enum_stays_inline() {
    let input = "enum Round { Alpha, Bravo, Charlie, Delta, Echo, Foxtrot, Golf, Hotel, India, Juliet, Kilo, Lima }";
    assert_fmt(input, input);
}

#[test]
fn format_enum_over_boundary_splits() {
    assert_fmt(
        "enum LongerBoundary { Alpha, Bravo, Charlie, Delta, Echo, Foxtrot, Golf, Hotel, India, Juliet, Kilo, Lima }",
        "enum LongerBoundary {\n    Alpha,\n    Bravo,\n    Charlie,\n    Delta,\n    Echo,\n    Foxtrot,\n    Golf,\n    Hotel,\n    India,\n    Juliet,\n    Kilo,\n    Lima,\n}",
    );
}

#[test]
fn format_declaration_keywords_generics_and_empty_bodies() {
    for (input, expected) in [
        (
            "#[opaque]\nexport struct Box<T>{value:T,}",
            "#[opaque]\nexport struct Box<T> {\n    value: T,\n}",
        ),
        (
            "#[opaque]\nenum Id<T>{Id(T),}",
            "#[opaque]\nenum Id<T> { Id(T) }",
        ),
        ("#[opaque]\nbrand Id=string", "#[opaque]\nbrand Id = string"),
        ("struct Empty<T>{}", "struct Empty<T> {}"),
        (
            "enum Payload{Tuple(),Record{}}",
            "enum Payload { Tuple(), Record {} }",
        ),
        ("type Shape={x:number}", "type Shape = {\n    x: number,\n}"),
        (
            "impl Box<T>{fn value(self):T{self.value}}",
            "impl Box<T> {\n    fn value(self): T {\n        self.value\n    }\n}",
        ),
        ("impl string{}", "impl string {}"),
    ] {
        assert_fmt(input, expected);
        assert_idempotent(input);
    }
}

#[test]
fn format_type_alias() {
    assert_fmt("type StringAlias = string", "type StringAlias = string");
}

#[test]
fn format_string_union_type() {
    assert_fmt(
        r#"export type ExpiryOption = "1h" | "1d" | "1w""#,
        r#"export type ExpiryOption = "1h" | "1d" | "1w""#,
    );
}

#[test]
fn format_string_union_type_normalizes_spacing() {
    assert_fmt(
        r#"type Status = "active"|"inactive"  |  "pending""#,
        r#"type Status = "active" | "inactive" | "pending""#,
    );
}

// ── Expressions ─────────────────────────────────────────────

#[test]
fn format_match() {
    assert_fmt(
        "const x = match route {Home -> \"home\",NotFound -> \"404\"}",
        "const x = match route {\n    Home -> \"home\",\n    NotFound -> \"404\",\n}",
    );
}

#[test]
fn format_pipe() {
    assert_fmt(
        "const _r = data|>transform|>format",
        "const _r = data |> transform |> format",
    );
}

#[test]
fn format_arrow() {
    assert_fmt("fn f(x) { x + 1 }", "fn f(x) {\n    x + 1\n}");
}

#[test]
fn format_blank_lines_between_items() {
    assert_fmt("const x = 1\nconst y = 2", "const x = 1\n\nconst y = 2");
}

// ── JSX ─────────────────────────────────────────────────────

#[test]
fn format_jsx_self_closing() {
    assert_fmt("<Button />", "<Button />");
}

#[test]
fn format_jsx_self_closing_with_props() {
    assert_fmt(
        r#"<Button label="Save" onClick={handleSave} />"#,
        r#"<Button label="Save" onClick={handleSave} />"#,
    );
}

#[test]
fn format_jsx_with_expr_child() {
    assert_fmt("<div>{x}</div>", "<div>{x}</div>");
}

#[test]
fn format_jsx_with_nested_elements() {
    assert_fmt(
        "<div><h1>Title</h1><p>Body</p></div>",
        "<div>\n    <h1>Title</h1>\n    <p>Body</p>\n</div>",
    );
}

#[test]
fn format_jsx_fragment() {
    assert_fmt("<>{x}</>", "<>{x}</>");
}

#[test]
fn format_jsx_comment() {
    assert_fmt(
        "<div>{/* comment */}<span>hi</span></div>",
        "<div>\n    {/* comment */}\n    <span>hi</span>\n</div>",
    );
}

#[test]
fn format_jsx_comment_only_child() {
    assert_fmt("<div>{/* comment */}</div>", "<div>{/* comment */}</div>");
}

// ── Blank line before final expression ──────────────────────

#[test]
fn format_blank_line_before_final_expr_in_multi_stmt_fn() {
    assert_fmt(
        "fn load(id: string): number {\n    const x = fetch(id)\n    const y = process(x)\n    x + y\n}",
        "fn load(id: string): number {\n    const x = fetch(id)\n    const y = process(x)\n\n    x + y\n}",
    );
}

#[test]
fn format_single_expr_fn_no_blank_line() {
    assert_fmt(
        "fn add(a: number, b: number): number { a + b }",
        "fn add(a: number, b: number): number {\n    a + b\n}",
    );
}

#[test]
fn format_already_has_blank_line_no_double() {
    // Even if the input doesn't have one, the formatter always produces
    // the canonical output with exactly one blank line before the last expr
    assert_fmt(
        "fn f(): number {\n    const x = 1\n\n    x\n}",
        "fn f(): number {\n    const x = 1\n\n    x\n}",
    );
}

#[test]
fn format_two_statement_block_gets_blank_line() {
    assert_fmt(
        "fn f(): number {\n    const x = 1\n    x\n}",
        "fn f(): number {\n    const x = 1\n\n    x\n}",
    );
}

#[test]
fn format_match_arm_block_body_blank_line() {
    assert_fmt(
        "const r = match x {\n    Some(v) -> {\n        const y = v + 1\n        y\n    },\n    None -> 0,\n}",
        "const r = match x {\n    Some(v) -> {\n        const y = v + 1\n\n        y\n    },\n    None -> 0,\n}",
    );
}

#[test]
fn format_lambda_block_body_blank_line() {
    assert_fmt(
        "fn f(x) {\n    const y = x + 1\n    y\n}",
        "fn f(x) {\n    const y = x + 1\n\n    y\n}",
    );
}

// ── Named arg punning ──────────────────────────────────────

#[test]
fn format_named_arg_punning() {
    assert_fmt("f(name: name, limit: 10)", "f(name:, limit: 10)");
}

#[test]
fn format_named_arg_no_pun_when_different() {
    assert_fmt("f(name: other)", "f(name: other)");
}

#[test]
fn format_named_arg_punning_already_punned() {
    assert_fmt("f(name:, limit:)", "f(name:, limit:)");
}

// ── Tuple types ────────────────────────────────────────

#[test]
fn format_tuple_type() {
    assert_fmt(
        "fn f(): Result<(string, number), Error> {}",
        "fn f(): Result<(string, number), Error> {}",
    );
}

#[test]
fn format_unit_type() {
    assert_fmt("fn f(): () {}", "fn f(): () {}");
}

// ── Tuple expressions ──────────────────────────────────

#[test]
fn format_tuple_expr() {
    assert_fmt("const x = (a, b)", "const x = (a, b)");
}

#[test]
fn format_tuple_expr_in_ok() {
    assert_fmt("Ok((product, reviews))", "Ok((product, reviews))");
}

// ── Tuple patterns ─────────────────────────────────────

#[test]
fn format_match_tuple_pattern() {
    assert_fmt(
        "const x = match row { { data: (true, n) } -> n, _ -> 0 }",
        "const x = match row {\n    { data: (true, n) } -> n,\n    _ -> 0,\n}",
    );
    assert_fmt(
        r#"const x = match point { (0, 0) -> "origin", (x, y) -> "other" }"#,
        "const x = match point {\n    (0, 0) -> \"origin\",\n    (x, y) -> \"other\",\n}",
    );
}

// ── Array patterns ─────────────────────────────────────

#[test]
fn format_match_array_pattern() {
    assert_fmt(
        r#"match items { [] -> "empty", [first, ..rest] -> first }"#,
        "match items {\n    [] -> \"empty\",\n    [first, ..rest] -> first,\n}",
    );
}

#[test]
fn format_match_array_pattern_with_wildcard_rest() {
    assert_fmt(
        r#"match items { [x, .._] -> x }"#,
        "match items {\n    [x, .._] -> x,\n}",
    );
}

// ── Subjectless (piped) match ──────────────────────────

#[test]
fn format_piped_match() {
    assert_fmt(
        r#"const x = value |> match { 1 -> "one", _ -> "other" }"#,
        "const x = value |> match {\n    1 -> \"one\",\n    _ -> \"other\",\n}",
    );
}

// ── Generic call expressions ───────────────────────────

#[test]
fn format_call_with_type_args() {
    assert_fmt("const x = Array<Todo>([])", "const x = Array<Todo>([])");
}

// ── Const tuple destructuring ──────────────────────────

#[test]
fn format_const_tuple_destructure() {
    assert_fmt("const (a, b) = getPoint()", "const (a, b) = getPoint()");
}

// ── Comments ───────────────────────────────────────────

#[test]
fn format_preserves_top_level_comments() {
    assert_fmt(
        "// section header\nconst x = 1",
        "// section header\nconst x = 1",
    );
}

#[test]
fn format_preserves_consecutive_comments() {
    assert_fmt(
        "// line 1\n// line 2\nconst x = 1",
        "// line 1\n// line 2\nconst x = 1",
    );
}

// ── Comments in blocks ────────────────────────────────

#[test]
fn format_preserves_comment_in_block() {
    assert_fmt(
        "fn f() {\n    // hello\n    const x = 1\n\n    x\n}",
        "fn f() {\n    // hello\n    const x = 1\n\n    x\n}",
    );
}

#[test]
fn format_preserves_comment_between_statements() {
    assert_fmt(
        "fn f() {\n    const x = 1\n    // middle comment\n    const y = 2\n\n    x + y\n}",
        "fn f() {\n    const x = 1\n    // middle comment\n    const y = 2\n\n    x + y\n}",
    );
}

#[test]
fn format_preserves_comment_before_final_expr() {
    assert_fmt(
        "fn f() {\n    const x = 1\n    // result\n    x\n}",
        "fn f() {\n    const x = 1\n    // result\n\n    x\n}",
    );
}

#[test]
fn format_preserves_block_comment_in_block() {
    assert_fmt(
        "fn f() {\n    /* block comment */\n    const x = 1\n\n    x\n}",
        "fn f() {\n    /* block comment */\n    const x = 1\n\n    x\n}",
    );
}

// ── Comments inside parameter / arg / element lists (#1088) ─

#[test]
fn format_preserves_comment_between_call_args() {
    assert_fmt(
        "f(a, /* middle */ b)",
        "f(\n    a,\n    /* middle */\n    b,\n)",
    );
}

#[test]
fn format_preserves_line_comment_between_call_args() {
    assert_fmt(
        "f(\n    a,\n    // explain b\n    b,\n)",
        "f(\n    a,\n    // explain b\n    b,\n)",
    );
}

#[test]
fn format_preserves_comment_between_construct_args() {
    assert_fmt(
        "User(\n    name: \"a\",\n    // their age\n    age: 30,\n)",
        "User(\n    name: \"a\",\n    // their age\n    age: 30,\n)",
    );
}

#[test]
fn format_preserves_comment_between_array_elements() {
    assert_fmt(
        "const xs = [1, /* skip */ 2, 3]",
        "const xs = [\n    1,\n    /* skip */\n    2,\n    3,\n]",
    );
}

#[test]
fn format_preserves_comment_between_record_fields() {
    assert_fmt(
        "struct User {\n    id: string,\n    // a person's name\n    name: string,\n}",
        "struct User {\n    id: string,\n    // a person's name\n    name: string,\n}",
    );
}

#[test]
fn format_preserves_comment_between_function_params() {
    assert_fmt(
        "fn add(\n    a: number,\n    // second operand\n    b: number,\n): number {\n    a + b\n}",
        "fn add(\n    a: number,\n    // second operand\n    b: number,\n): number {\n    a + b\n}",
    );
}

#[test]
fn format_preserves_doc_comment_before_definition() {
    assert_fmt(
        "/// the global counter\nconst count = 0",
        "/// the global counter\nconst count = 0",
    );
}

#[test]
fn idempotent_comment_between_call_args() {
    assert_idempotent("f(a, /* middle */ b)");
}

#[test]
fn idempotent_comment_between_record_fields() {
    assert_idempotent("struct User {\n    id: string,\n    // name\n    name: string,\n}");
}

// ── Tagged template literals ───────────────────────────

#[test]
fn format_tagged_template_simple() {
    assert_fmt("const q = sql`select 1`", "const q = sql`select 1`");
}

#[test]
fn format_tagged_template_with_interpolation() {
    assert_fmt(
        "const q = sql`${col} + ${delta}`",
        "const q = sql`${col} + ${delta}`",
    );
}

#[test]
fn format_tagged_template_member_tag() {
    assert_fmt("const q = db.sql`select 1`", "const q = db.sql`select 1`");
}

// ── Idempotency ────────────────────────────────────────

fn assert_idempotent(input: &str) {
    let first = format(input).expect("first format should succeed");
    let second = format(&first).expect("second format should succeed");
    assert_eq!(
        first, second,
        "\nFormatter is not idempotent!\n--- 1st ---\n{first}\n--- 2nd ---\n{second}"
    );
}

#[test]
fn idempotent_tuple_type_in_result() {
    assert_idempotent("fn f(id: Id): Result<(Product, Array<Review>), Error> { Ok((p, r)) }");
}

#[test]
fn idempotent_piped_match_with_tuple_patterns() {
    assert_idempotent(
        r#"const url = (cat, search) |> match { ("", "") -> "a", (c, "") -> "b", (_, q) -> "c" }"#,
    );
}

#[test]
fn idempotent_generic_call() {
    assert_idempotent("const (items, setItems) = Array<Todo>([])");
}

// ── Record spread ──────────────────────────────────────

#[test]
fn format_record_spread() {
    assert_fmt(
        "struct A { x: number, ...B, y: string }",
        "struct A {\n    x: number,\n    ...B,\n    y: string,\n}",
    );
}

#[test]
fn format_spread_in_construct() {
    assert_fmt(
        "const x = Todo(...t, done: true)",
        "const x = Todo(...t, done: true)",
    );
}

#[test]
fn format_jsx_keyword_prop() {
    assert_fmt(r#"<input type="text" />"#, r#"<input type="text" />"#);
}

#[test]
fn format_jsx_hyphenated_prop() {
    assert_fmt(
        r#"<Input aria-label="Share link" data-testid="input" />"#,
        r#"<Input aria-label="Share link" data-testid="input" />"#,
    );
}

#[test]
fn format_trailing_comments_between_items() {
    assert_fmt(
        "const x = 1\n// section\nconst y = 2",
        "const x = 1\n\n// section\nconst y = 2",
    );
}

// ── Line width wrapping ────────────────────────────────

#[test]
fn format_long_pipe_goes_vertical() {
    assert_fmt(
        "const data = Http.get(`https://example.com/very/long/url/that/exceeds/width`)|>Promise.await?|>Http.json|>Promise.await?",
        "const data = Http.get(`https://example.com/very/long/url/that/exceeds/width`)\n    |> Promise.await?\n    |> Http.json\n    |> Promise.await?",
    );
}

#[test]
fn format_short_pipe_stays_inline() {
    assert_fmt(
        "const _r = data|>transform|>format",
        "const _r = data |> transform |> format",
    );
}

#[test]
fn format_long_fn_params_go_multiline() {
    assert_fmt(
        "fn fetchProducts(category: string = \"\", search: string = \"\", limit: number = 20, skip: number = 0): Result<number, Error> {}",
        "fn fetchProducts(\n    category: string = \"\",\n    search: string = \"\",\n    limit: number = 20,\n    skip: number = 0,\n): Result<number, Error> {}",
    );
}

#[test]
fn format_short_fn_params_stay_inline() {
    assert_fmt(
        "fn add(a: number, b: number): number { a + b }",
        "fn add(a: number, b: number): number {\n    a + b\n}",
    );
}

#[test]
fn format_long_call_args_go_multiline() {
    assert_fmt(
        "const p = Product(id: ProductId(data.id), title: data.title, description: data.description, category: data.category, price: data.price)",
        "const p = Product(\n    id: ProductId(data.id),\n    title: data.title,\n    description: data.description,\n    category: data.category,\n    price: data.price,\n)",
    );
}

#[test]
fn format_short_call_args_stay_inline() {
    assert_fmt("f(a, b, c)", "f(a, b, c)");
}

// ── Blank line preservation ────────────────────────────

#[test]
fn format_preserves_blank_lines_between_statements() {
    assert_fmt(
        "fn f() {\n    const a = 1\n\n    const b = 2\n\n    a + b\n}",
        "fn f() {\n    const a = 1\n\n    const b = 2\n\n    a + b\n}",
    );
}

#[test]
fn format_no_blank_line_when_source_has_none() {
    assert_fmt(
        "fn f() {\n    const a = 1\n    const b = 2\n\n    a + b\n}",
        "fn f() {\n    const a = 1\n    const b = 2\n\n    a + b\n}",
    );
}

#[test]
fn format_preserves_blank_line_after_match_block() {
    let src = "fn f() {\n    const url = x |> match {\n        1 -> \"a\",\n    }\n\n    const data = y\n\n    Ok(data)\n}";
    assert_fmt(src, src);
}

// ── Foreign imports ─────────────────────────────────────────

#[test]
fn format_import_foreign_module() {
    assert_fmt(
        r#"import {useState,Suspense} from "react""#,
        r#"import { useState, Suspense } from "react""#,
    );
}

#[test]
fn format_import_trusted_named_export() {
    assert_fmt(
        r#"import {trusted,fetchUser} from "some-lib""#,
        r#"import { trusted, fetchUser } from "some-lib""#,
    );
}

#[test]
fn format_import_foreign_roundtrip() {
    let src = r#"import { useState, useEffect } from "react""#;
    assert_fmt(src, src);
}

// ── Destructured params ────────────────────────────────────

#[test]
fn format_destructured_param() {
    assert_fmt(
        "fn greet({name,age}:User) {\n    name\n}",
        "fn greet({ name, age }: User) {\n    name\n}",
    );
}

#[test]
fn format_destructured_arrow_param() {
    assert_fmt("fn f({x,y}) { x + y }", "fn f({ x, y }) {\n    x + y\n}");
}

#[test]
fn format_underscore_param() {
    assert_fmt(
        "fn f(_:number): number {\n    42\n}",
        "fn f(_: number): number {\n    42\n}",
    );
}

// ── Tuple index access ─────────────────────────────────

#[test]
fn format_tuple_index_access() {
    assert_fmt("const x = pair.0", "const x = pair.0");
}

#[test]
fn format_tuple_index_access_1() {
    assert_fmt("const x = pair.1", "const x = pair.1");
}

// ── JSX multi-line children ───────────────────────────────

#[test]
fn format_jsx_match_child_gets_own_lines() {
    assert_fmt(
        r#"<button>{match menuOpen { true -> <X size={24} />, false -> <Menu size={24} /> }}</button>"#,
        "<button>\n    {match menuOpen {\n        true -> <X size={24} />,\n        false -> <Menu size={24} />,\n    }}\n</button>",
    );
}

#[test]
fn format_jsx_sibling_expr_gets_newline() {
    assert_fmt(
        r#"<div><span>text</span>{match x { true -> "a", false -> "b" }}</div>"#,
        "<div>\n    <span>text</span>\n    {match x {\n        true -> \"a\",\n        false -> \"b\",\n    }}\n</div>",
    );
}

#[test]
fn format_jsx_multiline_tag_children_on_own_lines() {
    assert_fmt(
        "<Link to=\"/search\" className=\"text-2xl font-bold\" title=\"Home\" target=\"_blank\">京阪アクセント辞典</Link>",
        "<Link\n    to=\"/search\"\n    className=\"text-2xl font-bold\"\n    title=\"Home\"\n    target=\"_blank\"\n>\n    京阪アクセント辞典\n</Link>",
    );
}

#[test]
fn format_jsx_match_in_link_gets_own_lines() {
    assert_fmt(
        r#"<Link to="/login">{match session { Some(_) -> "account", None -> "login" }}</Link>"#,
        "<Link to=\"/login\">\n    {match session {\n        Some(_) -> \"account\",\n        None -> \"login\",\n    }}\n</Link>",
    );
}

#[test]
fn format_jsx_simple_expr_stays_inline() {
    // Simple (non-multiline) single expr child should stay inline
    assert_fmt("<span>{count}</span>", "<span>{count}</span>");
}

#[test]
fn idempotent_jsx_match_child() {
    assert_idempotent(
        r#"<button>{match menuOpen { true -> <X size={24} />, false -> <Menu size={24} /> }}</button>"#,
    );
}

#[test]
fn idempotent_jsx_multiline_tag_with_text() {
    assert_idempotent(
        "<Link to=\"/search\" className=\"text-2xl font-bold\" title=\"Home\" target=\"_blank\">京阪アクセント辞典</Link>",
    );
}

#[test]
fn format_match_arm_jsx_multiline_props_breaks_after_arrow() {
    assert_fmt(
        r#"match menuOpen { true -> <div className="absolute left-0 top-20 z-50 w-full border-b border-[var(--line)] bg-[var(--bg)] px-4 pb-4 sm:hidden"><ul>items</ul></div>, false -> <></> }"#,
        "match menuOpen {\n    true ->\n        <div\n            className=\"absolute left-0 top-20 z-50 w-full border-b border-[var(--line)] bg-[var(--bg)] px-4 pb-4 sm:hidden\"\n        >\n            <ul>items</ul>\n        </div>,\n    false -> <></>,\n}",
    );
}

#[test]
fn format_match_arm_jsx_short_props_stays_inline() {
    // JSX with few short props should stay on the same line as ->
    assert_fmt(
        r#"match x { true -> <X size={24} />, false -> <Y /> }"#,
        "match x {\n    true -> <X size={24} />,\n    false -> <Y />,\n}",
    );
}

#[test]
fn idempotent_match_arm_jsx_multiline_props() {
    assert_idempotent(
        r#"match menuOpen { true -> <div className="absolute left-0 top-20 z-50 w-full border-b border-[var(--line)] bg-[var(--bg)] px-4 pb-4 sm:hidden"><ul>items</ul></div>, false -> <></> }"#,
    );
}

// ── Array line breaking ──────────────────────────────────

#[test]
fn format_short_array_stays_inline() {
    assert_fmt("const x = [1, 2, 3]", "const x = [1, 2, 3]");
}

#[test]
fn format_long_array_goes_multiline() {
    assert_fmt(
        r#"const navItems: Array<NavItem> = [NavItem(to: "/", label: "Dashboard", icon: Grid), NavItem(to: "/board", label: "Board", icon: Columns), NavItem(to: "/backlog", label: "Backlog", icon: List)]"#,
        "const navItems: Array<NavItem> = [\n    NavItem(to: \"/\", label: \"Dashboard\", icon: Grid),\n    NavItem(to: \"/board\", label: \"Board\", icon: Columns),\n    NavItem(to: \"/backlog\", label: \"Backlog\", icon: List),\n]",
    );
}

#[test]
fn idempotent_long_array_with_constructors() {
    assert_idempotent(
        r#"const navItems: Array<NavItem> = [NavItem(to: "/", label: "Dashboard", icon: Grid), NavItem(to: "/board", label: "Board", icon: Columns), NavItem(to: "/backlog", label: "Backlog", icon: List)]"#,
    );
}

// ── JSX multiline arrow body in expression child ──────────

#[test]
fn format_jsx_arrow_with_multiline_jsx_body_breaks_after_arrow() {
    assert_fmt(
        r#"<nav className="flex-1 p-2">{items |> map((item) => <NavLink key={item.to} to={item.to} className="flex items-center gap-3 px-3 py-2 rounded-md"><span>{item.icon}</span>{item.label}</NavLink>)}</nav>"#,
        r#"<nav className="flex-1 p-2">
    {items |> map((item) =>
        <NavLink
            key={item.to}
            to={item.to}
            className="flex items-center gap-3 px-3 py-2 rounded-md"
        >
            <span>{item.icon}</span>
            {item.label}
        </NavLink>
    )}
</nav>"#,
    );
}

#[test]
fn idempotent_jsx_arrow_with_multiline_jsx_body() {
    assert_idempotent(
        r#"<nav className="flex-1 p-2">{items |> map((item) => <NavLink key={item.to} to={item.to} className="flex items-center gap-3 px-3 py-2 rounded-md"><span>{item.icon}</span>{item.label}</NavLink>)}</nav>"#,
    );
}

#[test]
fn format_jsx_arrow_simple_jsx_stays_inline() {
    // Arrow with inline JSX body should not break
    assert_fmt(
        r#"<div>{items |> map((x) => <span>{x}</span>)}</div>"#,
        r#"<div>{items |> map((x) => <span>{x}</span>)}</div>"#,
    );
}

// ── Member expressions with keyword names ──────────────────

#[test]
fn format_member_keyword_names() {
    assert_fmt("Date.from(x)", "Date.from(x)");
    assert_fmt("Number.parse(x)", "Number.parse(x)");
    assert_fmt("Router.match(path)", "Router.match(path)");
    assert_fmt("Array.for(items)", "Array.for(items)");
    assert_fmt("Schema.type(x)", "Schema.type(x)");
}

// ── Object destructuring ────────────────────────────────────

#[test]
fn format_object_destructure_preserves_rename() {
    assert_fmt(
        "const { data: issues, isLoading: loading } = hook()",
        "const { data: issues, isLoading: loading } = hook()",
    );
}

#[test]
fn format_object_destructure_without_rename() {
    assert_fmt(
        "const {  data ,  columns  } = hook()",
        "const { data, columns } = hook()",
    );
}

#[test]
fn format_object_destructure_mixed() {
    assert_fmt(
        "const { data: items, isLoading } = hook()",
        "const { data: items, isLoading } = hook()",
    );
}

// ── For Blocks ─────────────────────────────────────────────

#[test]
fn format_for_block_basic() {
    assert_fmt(
        "impl User {\n  fn display(self): string {\n  `${self.name}`\n}\n}",
        "impl User {\n    fn display(self): string {\n        `${self.name}`\n    }\n}",
    );
}

#[test]
fn format_for_block_with_trait() {
    assert_fmt(
        "impl Display for User {\nfn display(self): string {\n`${self.name}`\n}\n}",
        "impl Display for User {\n    fn display(self): string {\n        `${self.name}`\n    }\n}",
    );
}

#[test]
fn format_for_block_with_export() {
    assert_fmt(
        "impl User {\n  export fn display(self): string {\n  `${self.name}`\n}\n}",
        "impl User {\n    export fn display(self): string {\n        `${self.name}`\n    }\n}",
    );
}

#[test]
fn format_for_block_multiple_methods() {
    assert_fmt(
        "impl User {\nfn name(self): string { self.name }\nfn age(self): number { self.age }\n}",
        "impl User {\n    fn name(self): string {\n        self.name\n    }\n\n    fn age(self): number {\n        self.age\n    }\n}",
    );
}

#[test]
fn format_for_block_generic_type() {
    assert_fmt(
        "impl Array<Todo> {\nexport fn remaining(self): number {\nself |> filter(.done == false) |> length\n}\n}",
        "impl Array<Todo> {\n    export fn remaining(self): number {\n        self |> filter(.done == false) |> length\n    }\n}",
    );
}

#[test]
fn format_trait_decl_basic() {
    assert_fmt(
        "trait Display {\nfn display(self): string\n}",
        "trait Display {\n    fn display(self): string\n}",
    );
}

#[test]
fn format_trait_decl_with_default_impl() {
    assert_fmt(
        "trait Eq {\nfn eq(self,other:Self): boolean\nfn neq(self,other:Self): boolean {\n!(self |> eq(other))\n}\n}",
        "trait Eq {\n    fn eq(self, other: Self): boolean\n\n    fn neq(self, other: Self): boolean {\n        !(self |> eq(other))\n    }\n}",
    );
}

#[test]
fn idempotent_for_block() {
    let formatted =
        "impl Display for User {\n    fn display(self): string {\n        `${self.name}`\n    }\n}";
    assert_fmt(formatted, formatted);
}

#[test]
fn idempotent_trait_decl() {
    let formatted = "trait Display {\n    fn display(self): string\n}";
    assert_fmt(formatted, formatted);
}

// ── Comment idempotence ────────────────────────────────

#[test]
fn idempotent_block_comment_between_record_fields() {
    assert_idempotent(
        "struct User {\n    id: string,\n    /* the person's name */\n    name: string,\n}",
    );
}

#[test]
fn idempotent_line_comment_between_array_elements() {
    assert_idempotent("const xs = [\n    1,\n    // skip\n    2,\n    3,\n]");
}

#[test]
fn idempotent_block_comment_between_array_elements() {
    assert_idempotent("const xs = [\n    1,\n    /* skip */\n    2,\n    3,\n]");
}

#[test]
fn idempotent_line_comment_between_tuple_elements() {
    assert_idempotent("const pair = (\n    1,\n    // second\n    2,\n)");
}

#[test]
fn idempotent_block_comment_inside_construct_args() {
    assert_idempotent("User(\n    name: \"a\",\n    /* their age */\n    age: 30,\n)");
}

#[test]
fn idempotent_trailing_comment_at_end_of_function() {
    assert_idempotent("fn f(): number {\n    const x = 1\n\n    // return the answer\n    x\n}");
}

#[test]
fn idempotent_doc_comment_before_const() {
    assert_idempotent("/// the global counter\nconst count = 0");
}

#[test]
fn idempotent_doc_comment_before_function() {
    assert_idempotent("/// adds two numbers\nfn add(a: number, b: number): number {\n    a + b\n}");
}

#[test]
fn idempotent_doc_comment_before_type() {
    assert_idempotent(
        "/// a registered user\ntype User = {\n    id: string,\n    name: string,\n}",
    );
}

#[test]
fn idempotent_module_doc_comment_at_top() {
    assert_idempotent("//// Todo domain module\n\nconst version = 1");
}

#[test]
fn idempotent_module_doc_then_doc_then_plain() {
    assert_idempotent("//// module header\n/// item doc\n// plain\nconst x = 1");
}

#[test]
fn idempotent_blank_lines_between_definitions() {
    assert_idempotent("const a = 1\n\nconst b = 2\n\nconst c = 3");
}

#[test]
fn idempotent_blank_lines_between_functions() {
    assert_idempotent("fn one(): number {\n    1\n}\n\nfn two(): number {\n    2\n}");
}

#[test]
fn idempotent_mixed_comment_styles_before_imports() {
    assert_idempotent(
        r#"//// module header

// runtime deps
import { useState } from "react"
// dom helpers
import { render } from "react-dom""#,
    );
}

#[test]
fn idempotent_block_comment_between_call_args() {
    assert_idempotent("f(\n    a,\n    /* middle */\n    b,\n)");
}

#[test]
fn idempotent_line_comment_between_function_params() {
    assert_idempotent(
        "fn add(\n    a: number,\n    // second operand\n    b: number,\n): number {\n    a + b\n}",
    );
}

// ── Real-world fixture ────────────────────────────────

#[test]
fn idempotent_todo_app_todo_tg() {
    let src = include_str!("../../../../examples/todo-app/src/todo.tg");
    assert_idempotent(src);
}

// ── Single-expression closures keep their body (#1275) ──────

#[test]
fn format_zero_arg_closure_string_body() {
    assert_fmt(r#"const f = () => "poop""#, r#"const f = () => "poop""#);
}

#[test]
fn format_zero_arg_closure_with_alias_annotation() {
    assert_fmt(
        "type F = () -> string\nconst f: F = () => \"poop\"",
        "type F = () -> string\n\nconst f: F = () => \"poop\"",
    );
}

#[test]
fn format_one_arg_closure_single_expression_body() {
    assert_fmt("const f = (x) => x + 1", "const f = (x) => x + 1");
}

#[test]
fn format_zero_arg_closure_identifier_body() {
    assert_fmt("const f = () => x", "const f = () => x");
}

#[test]
fn format_zero_arg_closure_block_body() {
    assert_fmt(
        r#"const f = () => { "x" }"#,
        "const f = () => {\n    \"x\"\n}",
    );
}

#[test]
fn idempotent_zero_arg_closure_with_alias() {
    assert_idempotent("type F = () -> string\n\nconst f: F = () => \"poop\"\n");
}

#[test]
fn idempotent_one_arg_closure_single_expression() {
    assert_idempotent("const f = (x) => x + 1\n");
}

// ── use declarations ────────────────────────────────────────

#[test]
fn use_decl_reformats_pipe_rhs() {
    // Input pipe is long enough to force a break; arms use three different
    // source indentations (7, 8, 1 spaces) to prove they are all rewritten.
    assert_fmt(
        concat!(
            "fn f() {\n",
            "    use body <-\n",
            "       c.req.json()\n",
            "        |> await\n",
            "        |> parse<CreateBody>\n",
            " |> Result.guard((_) => c.json({ error: \"invalid body\" }, 400))\n",
            "    c.json(body, 200)\n",
            "}",
        ),
        concat!(
            "fn f() {\n",
            "    use body <- c.req.json()\n",
            "        |> await\n",
            "        |> parse<CreateBody>\n",
            "        |> Result.guard((_) => c.json({ error: \"invalid body\" }, 400))\n",
            "\n",
            "    c.json(body, 200)\n",
            "}",
        ),
    );
}

#[test]
fn use_decl_single_ident_idempotent() {
    assert_idempotent("fn f() {\n    use x <- Option.guard(a, b)\n\n    x\n}\n");
}

#[test]
fn use_decl_paren_destructure() {
    assert_fmt(
        "fn f() {\n    use (a,b) <- pair\n    a\n}",
        "fn f() {\n    use (a, b) <- pair\n\n    a\n}",
    );
}

#[test]
fn use_decl_brace_destructure() {
    assert_fmt(
        "fn f() {\n    use {a,b} <- record\n    a\n}",
        "fn f() {\n    use { a, b } <- record\n\n    a\n}",
    );
}

#[test]
fn use_decl_brace_destructure_with_rename() {
    assert_fmt(
        "fn f() {\n    use {a:x,b} <- record\n    x\n}",
        "fn f() {\n    use { a: x, b } <- record\n\n    x\n}",
    );
}

#[test]
fn use_decl_no_binding() {
    assert_fmt(
        "fn f() {\n    use <- wrap()\n    done\n}",
        "fn f() {\n    use <- wrap()\n\n    done\n}",
    );
}

#[test]
fn format_conditionals_and_else_if_chains() {
    assert_fmt(
        "const label=if age<13{\"child\"}else if age<18{\"teen\"}else{\"adult\"}",
        "const label = if age < 13 {\n    \"child\"\n} else if age < 18 {\n    \"teen\"\n} else {\n    \"adult\"\n}",
    );
    assert_fmt(
        "const value=if ready{const x=1\nx+1}else{0}",
        "const value = if ready {\n    const x = 1\n\n    x + 1\n} else {\n    0\n}",
    );
}

#[test]
fn format_conditional_comments_stay_at_branch_boundaries() {
    let source = concat!(
        "const value = if /* condition */\n",
        "ready // then\n",
        "{\n",
        "    // selected\n",
        "    1 // result\n",
        "} // alternative\n",
        "else /* fallback */\n",
        "{\n",
        "    0\n",
        "}",
    );
    assert_fmt(source, source);
    assert_idempotent(source);
}

#[test]
fn format_conditional_jsx_child() {
    assert_fmt(
        "<div>{if ready{<span>Yes</span>}else{<span>No</span>}}</div>",
        "<div>\n    {if ready {\n        <span>Yes</span>\n    } else {\n        <span>No</span>\n    }}\n</div>",
    );
}

#[test]
fn conditional_formatting_round_trips_nested_contexts() {
    for source in [
        "const result = if a { if b { 1 } else { 2 } } else if c { 3 } else { 4 }",
        "const result = (if ready { 1 } else { 2 }) + 3",
        "const result = choose(if ready { 1 } else { 2 }, 3)",
        "const result = if ready { [1, 2] } else { [3] } |> Array.map((x) => x + 1)",
        "const result = data |> choose((x) => if x > 0 { x } else { 0 })",
        "const result = if ready { <Button label=\"Ready\" /> } else { <Button label=\"Wait\" /> }",
        "<div>{if ready { <span>Yes</span> } else if waiting { <span>Wait</span> } else { <span>No</span> }}</div>",
        "const result = if ready {\n// branch\nconst x = load()\nx\n} /* between */ else if waiting { 1 } else {\n// fallback\n0\n}",
        "const result = if ready { choose(firstArgument, secondArgument, thirdArgument, fourthArgument, fifthArgument, sixthArgument, seventhArgument) } else { 0 }",
    ] {
        assert_idempotent(source);
    }
}

#[test]
fn pipe_projections_format_without_changing_scope() {
    assert_fmt(
        "const result=user|>send(_.profile.name,_.email)",
        "const result = user |> send(_.profile.name, _.email)",
    );
    assert_fmt("user|>_.profile.name", "user |> _.profile.name");
    assert_fmt(
        "user|>send(_.name,(other|>send(_.name)))",
        "user |> send(_.name, (other |> send(_.name)))",
    );
}

#[test]
fn catalog_types_and_runtime_array_evidence_roundtrip() {
    let source = "struct PathDefinition { name: string, path: string }\n#[satisfies(ReadonlyArray<PathDefinition>)]\nexport const paths = readonly [{ name: \"home\", path: \"/\" }]\nexport fn key(value: Type.Key<PathDefinition>): Type.Key<PathDefinition> { value }\nexport fn empty(): {} { {} }\nexport fn array(value: unknown): boolean { value is Array<unknown> }\n";
    let formatted = super::format_with_error(source).expect("catalog syntax");
    let before = crate::parser::Parser::parse(source).unwrap();
    let after = crate::parser::Parser::parse(&formatted).unwrap();
    assert_eq!(
        super::normalized_program(&before, source),
        super::normalized_program(&after, &formatted)
    );
    assert_eq!(format(&formatted).as_deref(), Some(formatted.as_str()));
}

#[test]
fn overload_declaration_terminators_and_comments_roundtrip() {
    for source in [
        "/// choose by contract\nexport fn choose(kind:\"count\"):number; // count contract\n\
         /// label contract\nexport fn choose(kind:\"label\"):string;\n\
         // dispatch implementation\nexport fn choose(kind){match kind{\"count\"->1,_->\"label\"}}",
        "struct Box{}\nimpl Box{\n/// numeric method\nexport fn choose(self,kind:\"count\"):number;\n\
         // string method\nexport fn choose(self,kind:\"label\"):string; // declaration tail\n\
         export fn choose(self,kind){match kind{\"count\"->1,_->\"label\"}}}",
        "#[class]struct Box{}\nimpl Box{fn constructor(kind:\"count\");\n\
         // extra constructor slot\nfn constructor(kind:\"label\",value:string);\n\
         fn constructor(kind,value){}}",
        "trait Mapper{\n/// text contract\nfn map(self,value:string):string;\n\
         // array contract\nfn map(self,value:Array<number>):Array<number>;}",
        "fn identity<T>(value:T):T;\nfn identity(value:number):number;\n\
         fn identity<T>(value){value}",
        "fn inspect(value:string):string /* contract note */;\nfn inspect(value){value}",
        "fn inspect(value:string):string // contract note\n;\nfn inspect(value){value}",
        "fn inspect(value:string) /* omitted result */;\nfn inspect(value){value}",
    ] {
        let formatted = super::format_with_error(source).expect(source);
        assert_eq!(
            formatted.matches(';').count(),
            source.matches(';').count(),
            "{formatted}"
        );
        let before = crate::parser::Parser::parse(source).unwrap();
        let after = crate::parser::Parser::parse(&formatted).unwrap();
        assert_eq!(
            super::normalized_program(&before, source),
            super::normalized_program(&after, &formatted),
            "{source}"
        );
        assert_eq!(
            format(&formatted).as_deref(),
            Some(formatted.as_str()),
            "{source}"
        );
    }
}

#[test]
fn overload_callable_intersections_keep_function_grouping() {
    let source = "type Callback=((string)->string)&((number)->number)";
    assert_fmt(
        source,
        "type Callback = ((string) -> string) & ((number) -> number)",
    );
    assert_idempotent(source);
}
