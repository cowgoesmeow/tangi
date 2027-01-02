"""Written call contracts remain visible through editor requests."""

from .conftest import at, completion_labels, def_locations, diag_errors, hover_text, open_doc


def test_generated_call_error_is_mapped_and_clears_on_unsaved_edit(lsp, tmp_path):
    uri = (tmp_path / "schema.tg").as_uri()
    invalid = '// 𐐀\nexport fn decode(input: unknown) { StandardSchema.validate(42, input) }'
    diagnostics = open_doc(lsp, uri, invalid)
    errors = diagnostics.errors or diag_errors(
        lsp.collect_notifications("textDocument/publishDiagnostics", uri=uri, timeout=10)
    )
    error = next(d for d in errors if d["code"] == "TS2345")
    assert error["range"]["start"]["line"] == 1, error
    lsp.drop_notifications("textDocument/publishDiagnostics")
    lsp.send("textDocument/didChange", {
        "textDocument": {"uri": uri, "version": 2},
        "contentChanges": [{"text": "export fn decode(input: string): string { input }"}],
    }, notification=True)
    recovered = lsp.collect_notifications("textDocument/publishDiagnostics", uri=uri, settle=0.5)
    assert recovered and not diag_errors(recovered), recovered
    assert not (tmp_path / "schema.ts").exists()


def test_generated_error_cannot_replace_a_newer_clean_edit(lsp, tmp_path):
    uri = (tmp_path / "superseded.tg").as_uri()
    lsp.open_doc(uri, "export fn decode(x: unknown) { StandardSchema.validate(42, x) }")
    lsp.send("textDocument/didChange", {
        "textDocument": {"uri": uri, "version": 2},
        "contentChanges": [{"text": "export fn decode(x: string): string { x }"}],
    }, notification=True)
    notifications = lsp.collect_notifications(
        "textDocument/publishDiagnostics", uri=uri, timeout=10, settle=0.5
    )
    assert notifications and notifications[-1]["params"]["version"] == 2, notifications
    assert not diag_errors(notifications), notifications


def test_other_files_in_workspace_edit_do_not_drop_generated_errors(lsp, tmp_path):
    schema = (tmp_path / "schema.tg").as_uri()
    peer = (tmp_path / "peer.tg").as_uri()
    lsp.open_doc(schema, "export fn decode(x: unknown) { StandardSchema.validate(42, x) }")
    lsp.open_doc(peer, "export fn read(): number { 1 }")
    peer_results = lsp.collect_notifications("textDocument/publishDiagnostics", uri=peer)
    assert peer_results and not diag_errors(peer_results)
    results = lsp.collect_notifications(
        "textDocument/publishDiagnostics", uri=schema, timeout=10, settle=0.6
    )
    assert any(d["code"] == "TS2345" for d in diag_errors(results)), results


def signature_help(lsp, uri, source, marker):
    line, character = at(source, marker, nth=source.count(marker) - 1, offset=len(marker))
    response = lsp.wait_response(lsp.send("textDocument/signatureHelp", {
        "textDocument": {"uri": uri},
        "position": {"line": line, "character": character},
    }))
    assert response is not None and "error" not in response, response
    return response["result"]


OVERLOADS = '''fn convert(value: true): number;
fn convert(value: false): string;
fn convert(value) {
    match value { true -> 1, false -> "number" }
}
const textResult = convert(true)
const numberResult = convert(false)
'''


def test_written_overload_hover_signature_and_navigation(lsp, tmp_path):
    uri = (tmp_path / "overload_editor.tg").as_uri()
    diagnostics = open_doc(lsp, uri, OVERLOADS)
    assert not diagnostics.errors, diagnostics.errors
    hover = hover_text(lsp.hover(uri, *at(OVERLOADS, 'convert(true)')))
    assert "true" in hover and "number" in hover
    help = signature_help(lsp, uri, OVERLOADS, 'convert(true')
    assert len(help["signatures"]) == 1, help
    assert "value: true" in help["signatures"][0]["label"]
    locations = def_locations(lsp.goto_definition(uri, *at(OVERLOADS, 'convert(true)')))
    lines = {location["range"]["start"]["line"] for location in locations}
    assert 0 in lines, locations
    assert any(location["range"]["end"]["line"] >= 4 for location in locations), locations


def test_references_distinguish_selected_written_contracts(lsp, tmp_path):
    uri = (tmp_path / "overload_references.tg").as_uri()
    open_doc(lsp, uri, OVERLOADS)
    response = lsp.references(uri, *at(OVERLOADS, 'convert(true)'))
    assert response is not None and "error" not in response, response
    lines = {location["range"]["start"]["line"] for location in response["result"]}
    assert lines == {0, 5}, response
    response = lsp.references(uri, *at(OVERLOADS, 'convert(false)'))
    lines = {location["range"]["start"]["line"] for location in response["result"]}
    assert lines == {1, 6}, response


def test_named_argument_signature_uses_declared_slot(lsp, tmp_path):
    uri = (tmp_path / "named_signature.tg").as_uri()
    source = 'fn label(first: string, last: string): string { first + last }\nconst result = label(last: "B", first: "A")\n'
    open_doc(lsp, uri, source)
    help = signature_help(lsp, uri, source, 'label(last: ')
    assert help["activeParameter"] == 1, help
    help = signature_help(lsp, uri, source, 'label(last: "B", first: ')
    assert help["activeParameter"] == 0, help


def test_constructor_field_binding_navigates_to_storage(lsp, tmp_path):
    uri = (tmp_path / "constructor_field_editor.tg").as_uri()
    source = '''#[class]
struct Failure { readonly code: string }
impl Failure {
    fn constructor(self.code, message: string) { }
}
const failure = Failure("E_IO", "read failed")
'''
    diagnostics = open_doc(lsp, uri, source)
    assert not diagnostics.errors, diagnostics.errors
    position = at(source, "self.code", offset=len("self."))
    hover = hover_text(lsp.hover(uri, *position))
    assert "code" in hover and "string" in hover, hover
    locations = def_locations(lsp.goto_definition(uri, *position))
    assert any(location["range"]["start"]["line"] == 1 for location in locations), locations


def test_generic_defaults_and_named_parameter_completions(lsp, tmp_path):
    uri = (tmp_path / "generic_editor.tg").as_uri()
    source = 'fn identity<T = string>(value: T): T { value }\nconst result = identity<string>(value: "hello")\n'
    diagnostics = open_doc(lsp, uri, source)
    assert not diagnostics.errors, diagnostics.errors
    help = signature_help(lsp, uri, source, "identity<string>(")
    assert "<T = string>" in help["signatures"][0]["label"], help
    labels = completion_labels(lsp.completion(uri, *at(source, "value: \"hello\"", offset=3)))
    assert "value:" in labels, labels


def test_r1_control_ordinary_signature_and_reference(lsp, tmp_path):
    uri = (tmp_path / "ordinary_editor_control.tg").as_uri()
    source = 'fn increment(value: number): number { value + 1 }\nconst result = increment(2)\n'
    diagnostics = open_doc(lsp, uri, source)
    assert not diagnostics.errors, diagnostics.errors
    help = signature_help(lsp, uri, source, "increment(")
    assert len(help["signatures"]) == 1 and "value: number" in help["signatures"][0]["label"]
    references = lsp.references(uri, *at(source, "increment(2)"))["result"]
    assert {location["range"]["start"]["line"] for location in references} == {0, 1}


def test_invalid_overload_prefix_has_no_viable_signature(lsp, tmp_path):
    uri = (tmp_path / "overload_invalid_prefix.tg").as_uri()
    source = OVERLOADS + 'const invalid = convert("wrong")\n'
    diagnostics = open_doc(lsp, uri, source)
    assert diagnostics.errors, diagnostics
    help = signature_help(lsp, uri, source, 'convert("wrong"')
    assert help["signatures"] == [], help


def test_named_overload_completion_uses_checked_candidate(lsp, tmp_path):
    uri = (tmp_path / "overload_named_editor.tg").as_uri()
    source = OVERLOADS + 'const named = convert(value: true)\n'
    open_doc(lsp, uri, source)
    help = signature_help(lsp, uri, source, "convert(value: ")
    assert len(help["signatures"]) == 1, help
    assert "value: true" in help["signatures"][0]["label"], help
    labels = completion_labels(lsp.completion(uri, *at(source, "convert(value:", offset=len("convert(val"))))
    assert "value:" in labels, labels


def test_imported_overload_alias_navigates_to_written_source(lsp, tmp_path):
    dependency = tmp_path / "contracts.tg"
    dependency.write_text(OVERLOADS.replace("fn convert", "export fn convert"))
    uri = (tmp_path / "imported_overload.tg").as_uri()
    source = 'import { convert as alias } from "./contracts"\nconst result = alias(true)\n'
    diagnostics = open_doc(lsp, uri, source)
    assert not diagnostics.errors, diagnostics.errors
    locations = def_locations(lsp.goto_definition(uri, *at(source, "alias(true)")))
    assert locations and all(location["uri"] == dependency.as_uri() for location in locations), locations
    assert any(location["range"]["start"]["line"] == 0 for location in locations), locations


def test_promise_instance_members_are_receiver_specific(lsp, tmp_path):
    uri = (tmp_path / "promise_members_editor.tg").as_uri()
    source = 'fn inspect(pending: Promise<number>, value: number) { pending.then(fn(result) { result }) value.toString() }\n'
    open_doc(lsp, uri, source)
    labels = completion_labels(lsp.completion(uri, *at(source, "pending.then", offset=len("pending."))))
    assert {"then", "catch", "finally"} <= set(labels), labels
    labels = completion_labels(lsp.completion(uri, *at(source, "value.toString", offset=len("value."))))
    assert not {"then", "catch", "finally"} & set(labels), labels


def test_import_probe_locals_do_not_leak_into_global_completion(lsp, tmp_path):
    (tmp_path / "host.ts").write_text("export function read(): number { return 1 }")
    (tmp_path / "tsconfig.json").write_text('{"compilerOptions":{"strict":true,"types":[]}}')
    uri = (tmp_path / "scope.tg").as_uri()
    source = 'import { read } from "./host"\nexport fn fetchCount() { read() }\n'
    assert not open_doc(lsp, uri, source).errors
    labels = completion_labels(lsp.completion(uri, 2, 0))
    assert "read" in labels and "fetchCount" in labels
    assert "TangiOption" not in labels
