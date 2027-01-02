//! Phase 10: test the pinned public Rust surface independently of the JSON bridge.
use std::path::Path;

use super::Project;
use crate::interop::TsType;

#[test]
fn typed_checker_resolves_imports_calls_and_context_in_one_lease() {
    let dir = tempfile::tempdir().unwrap();
    let sdk = dir.path().join("sdk.d.ts");
    std::fs::write(
        &sdk,
        "export declare function map(fn: (s: string) => number): number;",
    )
    .unwrap();
    let source = "import { map } from './sdk'; export const size = map(text => text.length);";
    let mut project = Project::open(dir.path()).unwrap();
    let file = dir.path().join("main.ts");
    let snapshot = project.snapshot(&file, source).unwrap();
    let data = snapshot.session.snapshot_data(snapshot.id).unwrap();
    let program = data
        .get_program(tsrs_project::Handle(snapshot.project))
        .unwrap();
    let file = program.get_source_file(file.to_str().unwrap()).unwrap();
    let at = |needle: &str| {
        tsrs_ast::get_node_at_position(file, source.find(needle).unwrap() as u32, false)
    };
    let module = program
        .get_resolved_module_from_module_specifier(file, file.imports()[0])
        .unwrap();
    assert_eq!(Path::new(module.resolved_file_name), sdk);

    // Keep every pointer inside one checker lease. No protocol calls while held.
    let mut checker = program.get_type_checker(&Default::default());
    // get_node_at_position returns the containing syntax node, not a token.
    let callee = at("map(").expression().unwrap();
    let alias = checker.get_symbol_at_location_exported(callee).unwrap();
    let declaration = checker.get_aliased_symbol(alias).declarations()[0];
    let origin = tsrs_ast::get_source_file_of_node(declaration).unwrap();
    assert_eq!(Path::new(origin.file_name()), sdk);
    assert_eq!(declaration.kind(), tsrs_ast::Kind::FunctionDeclaration);

    let call = callee.parent().unwrap();
    let signature = checker.get_resolved_signature_exported(call);
    let result = checker.get_return_type_of_signature_exported(signature);
    let expression = checker.get_type_at_location(call);
    let parameter = checker.get_type_at_location(at("text.length").expression().unwrap());
    let arrow = at("text =>").parent().unwrap();
    let callback = checker.get_type_at_location(arrow);
    let context = checker.get_contextual_type_for_argument_at_index_exported(call, 0);
    let number = checker.get_number_type();
    let string = checker.get_string_type();
    assert!(result == number && expression == number && parameter == string);
    assert!(checker.is_type_assignable_to_exported(callback, context));
    assert!(!checker.is_type_assignable_to_exported(number, context));
}

#[test]
fn selected_fields_survive_an_opaque_recursive_builder() {
    let dir = tempfile::tempdir().unwrap();
    let mut project = Project::open(dir.path()).unwrap();
    let source = "interface Row { label: string; payload: unknown; next(): Row }
        declare const row: Row; const chained = row.next().next().label;";
    let file = dir.path().join("main.ts");
    let snapshot = project.snapshot(&file, source).unwrap();
    assert!(snapshot.diagnostics().unwrap().is_empty());
    let at = |name: &str| snapshot.type_at(source.find(name).unwrap()).unwrap();
    let row = at("row:");
    assert_eq!(row.project().unwrap(), TsType::Named("Row".into()));
    let string = TsType::Primitive("string".into());
    assert_eq!(row.property("label").unwrap().project().unwrap(), string);
    assert!(row.lookup_property("lable").unwrap().is_none());
    assert_eq!(
        row.property("payload").unwrap().project().unwrap(),
        TsType::Unknown
    );
    assert_eq!(at("chained").project().unwrap(), string);
}

#[test]
fn symbols_project_and_unsupported_types_name_the_construct_and_remediation() {
    let dir = tempfile::tempdir().unwrap();
    let mut project = Project::open(dir.path()).unwrap();
    let source = "declare const integer: bigint; declare const token: unique symbol; declare const key: symbol;";
    let file = dir.path().join("main.ts");
    let snapshot = project.snapshot(&file, source).unwrap();
    for binding in ["token", "key"] {
        assert_eq!(
            snapshot
                .type_at(source.find(binding).unwrap())
                .unwrap()
                .project()
                .unwrap(),
            TsType::Named("symbol".into())
        );
    }
    let error = snapshot
        .type_at(source.find("integer").unwrap())
        .unwrap()
        .project()
        .unwrap_err();
    assert!(error.contains("bigint"), "{error}");
    assert!(error.contains("typed TypeScript wrapper"), "{error}");
    assert!(!error.contains("flags"), "{error}");
}
