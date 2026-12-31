use std::process::Command;
use tangi_core::{
    checker::{self, Checker},
    codegen::Codegen,
    diagnostic::Severity,
    parser::Parser,
};

fn errors(source: &str) -> Vec<tangi_core::diagnostic::Diagnostic> {
    let program = Parser::new(source).parse_program().expect("parse");
    Checker::new()
        .check_full(&program)
        .0
        .into_iter()
        .filter(|d| d.severity == Severity::Error)
        .collect()
}

#[test]
fn defaults_allow_required_fields_after_defaults_and_only_earlier_self() {
    assert!(
        errors(
            "struct Entry { first: number = 2, required: string, next: number = self.first + 1 }"
        )
        .is_empty()
    );
    assert!(!errors("struct Entry { first: number = self.next, next: number = 2 }").is_empty());
    assert!(!errors("struct Entry { first: number = self.first }").is_empty());
}

#[test]
fn input_types_check_omission_generics_and_opaque_boundaries() {
    assert!(errors("struct Entry<T> { value: T, enabled: boolean = true }\nfn accept(input: Entry.Input<number>) { input }\nconst x = accept({ value: 3 })").is_empty());
    assert!(!errors("struct Entry { required: number, enabled: boolean = true }\nfn accept(input: Entry.Input) { input }\nconst x = accept({ enabled: false })").is_empty());
    assert!(
        !errors(
            "#[opaque]\nstruct Secret { value: number = 1 }\nfn accept(input: Secret.Input) { input }"
        )
        .is_empty()
    );
    assert!(!errors("struct Entry { value: number = 1 }\nfn accept(input: Entry.Input) { input }\nconst x = accept({ value: None })").is_empty());
    assert!(!errors("struct Entry { value: number = 1 }\nfn read(input: Entry.Input): number { input.value }").is_empty());
    assert!(errors("struct Entry { value: number = 1 }\nfn read(input: Entry.Input): Option<number> { input.value }").is_empty());
    assert!(!errors("struct Entry { value: number = 1 }\nstruct Required { value: number }\nfn bad(input: Entry.Input) { Required { ...input } }").is_empty());
    assert!(!errors("struct Entry { value: number = 1 }\nfn bad(input: { value: Option<number> }) { Entry { ...input } }").is_empty());
}

#[test]
fn unwrap_default_rejects_implicit_primitive_and_required_field_defaults() {
    assert!(!errors("fn bad(value: Option<number>) { Option.unwrapOrDefault(value) }").is_empty());
    assert!(!errors("struct Entry { value: number }\nfn bad(value: Option<Entry>) { value |> Option.unwrapOrDefault }").is_empty());
}

#[test]
fn callable_constructors_apply_present_values_and_lazy_defaults() {
    let source = r#"
export struct Entry { base: number = 3, next: number = self.base + 1, enabled: boolean = true, label: string = "default" }
export fn restore(value: Option<Entry>): Entry { Option.unwrapOrDefault(value) }
export fn piped(value: Option<Entry>): Entry { value |> Option.unwrapOrDefault }
export fn make(): Entry { Entry { base: 0, enabled: false, label: "" } }
export struct Fresh { tick: () -> number, first: number = self.tick(), second: number = self.tick() }
export struct Box<T> { value: T, active: boolean = true }
fn input(): number { 7 }
export struct FromInput { result: number = input() }
#[opaque]
export struct Secret { base: number = 4, next: number = self.base + 1 }
export fn secret(): number {
    const value = Secret {}
    value.next
}
"#;
    let program = Parser::new(source).parse_program().expect("parse");
    let (diagnostics, types, invalid, shadowed) = Checker::new().check_full(&program);
    assert!(
        diagnostics.iter().all(|d| d.severity != Severity::Error),
        "{diagnostics:?}"
    );
    let typed = checker::lower_to_typed(program, &types, &invalid, &shadowed, &Default::default());
    let emitted = Codegen::new().preview_lowering(&typed);
    assert!(emitted.diagnostics.is_empty(), "{:?}", emitted.diagnostics);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("output.ts");
    std::fs::write(&path, format!("{}\nif (FromInput({{}}).result !== 7 || FromInput({{ result: 0 }}).result !== 0) throw Error('default function capture');\nconst constructorInput: Entry.Input = {{ base: 0, enabled: false, label: '' }};\nconst x = Entry(constructorInput);\nif (x.next !== 1 || x.enabled !== false || x.label !== '' || Object.keys(x).length !== 4) throw Error('present values');\nif (restore(undefined).next !== 4 || piped(undefined).base !== 3 || restore(x) !== x || make().next !== 1) throw Error('defaults');\nlet calls = 0;\nconst tick = () => ++calls;\nconst fresh = Fresh({{tick}});\nconst overridden = Fresh({{tick, first: 0}});\nif (fresh.first !== 1 || fresh.second !== 2 || overridden.first !== 0 || overridden.second !== 3 || calls !== 3) throw Error('evaluation order');\nconst boxed: Box.Input<number> = {{value: 3}};\nif (Box(boxed).active !== true || secret() !== 5) throw Error('generic or opaque defaults');\n// @ts-expect-error opaque structs expose no Input\ntype HiddenInput = Secret.Input;\n// @ts-expect-error opaque structs expose no constructor value\ntype HiddenConstructor = typeof Secret;\n", emitted.code)).unwrap();
    let tsc = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../node_modules/typescript/bin/tsc");
    let checked = Command::new("bun")
        .arg(tsc)
        .args([
            "--strict",
            "--noEmit",
            "--skipLibCheck",
            "--target",
            "ES2022",
            "--module",
            "ESNext",
        ])
        .arg(&path)
        .output()
        .expect("TypeScript required");
    assert!(
        checked.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&checked.stdout),
        emitted.code
    );
    let run = Command::new("bun")
        .arg(&path)
        .output()
        .expect("Bun required");
    assert!(
        run.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&run.stderr),
        emitted.code
    );
}
