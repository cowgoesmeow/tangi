"""Structural TypeScript navigation and generic editor signatures."""

import re
import subprocess
from pathlib import Path

import pytest

from .conftest import at, def_locations, diag_errors, hover_text, open_doc


def _project(lsp, tmp_path, declaration, expression='identity<string>("a", "b")'):
    target = tmp_path / "foreign.ts"
    target.write_text(declaration)
    source = 'import { identity as local } from "./foreign"\nconst value = ' + expression.replace("identity", "local") + '\n'
    uri = (tmp_path / "main.tg").as_uri()
    open_doc(lsp, uri, source)
    return uri, source, target


@pytest.mark.parametrize("calls", [
    "export const zero: number = sum()\nexport const two: number = sum(1, 2)\n",
    "export const two: number = sum(1, 2)\nexport const zero: number = sum()\n",
])
def test_rest_calls_are_independent_of_first_import_signature(lsp, tmp_path, calls):
    (tmp_path / "foreign.ts").write_text(
        "export function sum(...values: number[]): number { return values.length; }\n"
    )
    source = 'import { sum } from "./foreign"\n' + calls
    errors = open_doc(lsp, (tmp_path / "main.tg").as_uri(), source).errors
    assert errors == [], errors


def test_production_import_cannot_reach_a_suite_through_typescript(lsp, tmp_path):
    (tmp_path / "secret.test.tg").write_text("export const secret = 42\n")
    (tmp_path / "bridge.ts").write_text("import './secret.test'; export const value = 42;\n")
    source = 'import { value } from "./bridge"\nexport const answer = value\n'
    errors = open_doc(lsp, (tmp_path / "main.tg").as_uri(), source).errors
    assert any("test-only module" in error["message"] for error in errors), errors


def test_definition_selects_exact_identifier_not_prefix_or_comment(lsp, tmp_path):
    declaration = ('// export function identity() {}\n'
                   'export function identityExtra() {}\n'
                   '/** identity documentation */\n'
                   'export function identity<T>(first: T, second: T): T { return first; }\n')
    uri, source, target = _project(lsp, tmp_path, declaration)
    locations = def_locations(lsp.goto_definition(uri, *at(source, "local", nth=1)))
    assert locations == [{"uri": target.as_uri(), "range": {
        "start": {"line": 3, "character": 16},
        "end": {"line": 3, "character": 24},
    }}]


def test_generic_hover_preserves_types_and_jsdoc(lsp, tmp_path):
    declaration = ('/** Choose the first value.\n * @param first Preferred value.\n */\n'
                   'export function identity<T extends string>(first: T, second: T): T { return first; }\n')
    uri, source, _ = _project(lsp, tmp_path, declaration)
    text = hover_text(lsp.hover(uri, *at(source, "local", nth=1)))
    assert 'identity<T extends string>(first: T, second: T): T' in text
    assert 'Choose the first value.' in text
    assert '@param first Preferred value.' in text
    assert 'return first' not in text


def test_generic_signature_help_counts_arguments_not_string_commas(lsp, tmp_path):
    declaration = ('/** Choose a value. */\n'
                   'export function identity<T>(first: T, second: T): T { return first; }\n')
    uri, source, _ = _project(lsp, tmp_path, declaration, 'identity<string>("a,(", "b")')
    line, character = at(source, '"b"')
    request = lsp.send('textDocument/signatureHelp', {
        'textDocument': {'uri': uri},
        'position': {'line': line, 'character': character + 1},
    })
    response = lsp.wait_response(request)
    result = response['result']
    assert result['activeParameter'] == 1
    signature = result['signatures'][0]
    assert 'identity<T>(first: T, second: T): T' in signature['label']
    assert [p['label'] for p in signature['parameters']] == ['first: T', 'second: T']
    assert 'Choose a value.' in signature['documentation']['value']


def test_definition_follows_named_reexport(lsp, tmp_path):
    target = tmp_path / 'implementation.ts'
    target.write_text('export function original<T>(value: T): T { return value; }\n')
    uri, source, _ = _project(lsp, tmp_path, 'export { original as identity } from "./implementation";\n', 'identity(1)')
    locations = def_locations(lsp.goto_definition(uri, *at(source, 'local', nth=1)))
    assert locations[0]['uri'] == target.as_uri()
    assert locations[0]['range'] == {
        'start': {'line': 0, 'character': 16},
        'end': {'line': 0, 'character': 24},
    }


def test_declaration_file_multiline_identifier_range(lsp, tmp_path):
    target = tmp_path / 'foreign.d.ts'
    target.write_text('/** Generic declaration. */\nexport declare function\n  identity<T>(value: T): T;\n')
    source = 'import { identity } from "./foreign"\nconst value = identity(1)\n'
    uri = (tmp_path / 'main.tg').as_uri()
    open_doc(lsp, uri, source)
    locations = def_locations(lsp.goto_definition(uri, *at(source, 'identity', nth=1)))
    assert locations == [{'uri': target.as_uri(), 'range': {
        'start': {'line': 2, 'character': 2},
        'end': {'line': 2, 'character': 10},
    }}]
    text = hover_text(lsp.hover(uri, *at(source, 'identity', nth=1)))
    assert 'identity<T>(value: T): T' in text
    assert 'Generic declaration.' in text


@pytest.mark.parametrize("declaration", [
    'export function identityExtra() {}\n',
    'export { missing as identity } from "./implementation";\n',
    'export * from "./implementation";\n',
])
def test_missing_export_does_not_jump_to_file_top(lsp, tmp_path, declaration):
    (tmp_path / "implementation.ts").write_text("export function identityExtra() {}\n")
    uri, source, _ = _project(lsp, tmp_path, declaration, 'identity(1)')
    assert def_locations(lsp.goto_definition(uri, *at(source, 'local', nth=1))) == []


def test_generic_default_export_through_named_reexport(lsp, tmp_path):
    target = tmp_path / 'implementation.ts'
    target.write_text('/** Default identity. */\nexport default function original<T>(value: T): T { return value; }\n')
    uri, source, _ = _project(
        lsp, tmp_path, 'export { default as identity } from "./implementation";\n', 'identity(1)',
    )
    locations = def_locations(lsp.goto_definition(uri, *at(source, 'local', nth=1)))
    assert locations == [{'uri': target.as_uri(), 'range': {
        'start': {'line': 1, 'character': 24},
        'end': {'line': 1, 'character': 32},
    }}]
    text = hover_text(lsp.hover(uri, *at(source, 'local', nth=1)))
    assert 'original<T>(value: T): T' in text
    assert 'Default identity.' in text


@pytest.mark.parametrize("literal, inferred", [("42", "number"), ("true", "boolean"), ('"one"', "string")])
def test_constant_hover_preserves_initializer_and_inferred_type(lsp, tmp_path, literal, inferred):
    target = tmp_path / "foreign.ts"
    target.write_text(f"/** Current count. */\nexport const count = {literal};\n")
    source = 'import { count as total } from "./foreign"\nconst value = total\n'
    uri = (tmp_path / "main.tg").as_uri()
    open_doc(lsp, uri, source)
    for occurrence in (0, 1):
        text = hover_text(lsp.hover(uri, *at(source, "total", nth=occurrence)))
        assert f"count = {literal}" in text
        assert f"total: {inferred}" in text
        assert "Current count." in text


def test_annotated_constant_hover_preserves_type_and_value(lsp, tmp_path):
    target = tmp_path / "foreign.ts"
    target.write_text('export const label: string = "ready";\n')
    source = 'import { label } from "./foreign"\nconst value = label\n'
    uri = (tmp_path / "main.tg").as_uri()
    open_doc(lsp, uri, source)
    text = hover_text(lsp.hover(uri, *at(source, "label", nth=1)))
    assert 'label: string = "ready"' in text
    assert "label: string" in text


def _barrel(tmp_path):
    target = tmp_path / "implementation.ts"
    target.write_text(
        "/** Increment a number. */\n"
        "export function original(value: number): number { return value + 1; }\n"
    )
    (tmp_path / "aliases.ts").write_text(
        'export { original as increment } from "./implementation";\n'
    )
    (tmp_path / "barrel.ts").write_text('export * from "./aliases";\n')
    return target


def _signature(lsp, uri, source, argument):
    line, character = at(source, argument)
    message = lsp.send("textDocument/signatureHelp", {
        "textDocument": {"uri": uri},
        "position": {"line": line, "character": character},
    })
    response = lsp.wait_response(message)
    assert response and "error" not in response, response
    return response["result"]


def test_imported_tangi_signature_help_includes_active_argument(lsp, tmp_path):
    (tmp_path / "cost.tg").write_text("export fn cost(price: number, qty: number) { price * qty }")
    uri = (tmp_path / "main.tg").as_uri()
    source = 'import { cost } from "./cost"\nconst total = cost(12, 3)'
    assert not open_doc(lsp, uri, source).errors
    help_info = _signature(lsp, uri, source, "3)")
    assert help_info["activeParameter"] == 1, help_info
    assert "qty" in help_info["signatures"][0]["parameters"][1]["label"], help_info


def _foreign_editor_answer(lsp, uri, source, argument):
    position = at(source, "local(")
    return (
        def_locations(lsp.goto_definition(uri, *position)),
        hover_text(lsp.hover(uri, *position)),
        _signature(lsp, uri, source, argument),
    )


def test_export_star_and_alias_preserve_foreign_editor_information(lsp, tmp_path):
    target = _barrel(tmp_path)
    source = 'import { increment as local } from "./barrel"\nconst result = local(41)\n'
    uri = (tmp_path / "main.tg").as_uri()
    assert not open_doc(lsp, uri, source).errors
    locations, hover, signature = _foreign_editor_answer(lsp, uri, source, "41")
    assert locations == [{"uri": target.as_uri(), "range": {
        "start": {"line": 1, "character": 16},
        "end": {"line": 1, "character": 24},
    }}]
    assert "original(value: number): number" in hover
    assert "Increment a number." in hover
    assert signature["activeParameter"] == 0
    assert "original(value: number): number" in signature["signatures"][0]["label"]
    assert signature["signatures"][0]["parameters"] == [{"label": "value: number"}]


@pytest.mark.parametrize("body,expected_type", [
    ("fn run(local: number): number { local(1) }\n", "number"),
    ("fn run(): number {\n    const local = 2\n    local(1)\n}\n", "2"),
])
def test_shadowed_foreign_alias_never_uses_foreign_definition_or_signature(
    lsp, tmp_path, body, expected_type
):
    target = _barrel(tmp_path)
    source = 'import { increment as local } from "./barrel"\n' + body
    uri = (tmp_path / "shadow.tg").as_uri()
    open_doc(lsp, uri, source)
    locations, hover, signature = _foreign_editor_answer(lsp, uri, source, "1)")
    assert all(location["uri"] != target.as_uri() for location in locations)
    assert locations and all(location["uri"] == uri for location in locations)
    assert f"local: {expected_type}" in hover, hover
    assert "Increment a number." not in hover
    assert "original(" not in hover
    assert signature is None or not signature["signatures"]


def test_foreign_editor_recovers_after_broken_edit_and_matches_clean_diagnostics(
    lsp, tmp_path, request
):
    _barrel(tmp_path)
    path = tmp_path / "main.tg"
    uri = path.as_uri()
    valid = 'import { increment as local } from "./barrel"\nconst result = local(41)\n'
    path.write_text(valid)
    assert not open_doc(lsp, uri, valid).errors
    initial = _foreign_editor_answer(lsp, uri, valid, "41")
    invalid = valid.replace("41", '"wrong"')
    for version, source in [(2, valid + "const unfinished =\n"), (3, invalid)]:
        lsp.send("textDocument/didChange", {
            "textDocument": {"uri": uri, "version": version},
            "contentChanges": [{"text": source}],
        }, notification=True)
        notifications = lsp.collect_notifications(
            "textDocument/publishDiagnostics", uri=uri, timeout=10,
        )
        assert notifications, "edit must publish diagnostics"
        errors = diag_errors(notifications[-1:])
        assert errors, errors
        argument = "41" if version == 2 else '"wrong"'
        assert _foreign_editor_answer(lsp, uri, source, argument) == initial

    clean_uri = (tmp_path / "clean.tg").as_uri()
    clean_errors = open_doc(lsp, clean_uri, invalid).errors
    assert errors == clean_errors
    assert _foreign_editor_answer(lsp, clean_uri, invalid, '"wrong"') == initial
    [argument_error] = [error for error in errors if error["code"] == "TS2345"]
    assert argument_error["range"]["start"] == {"line": 1, "character": invalid.splitlines()[1].index('"wrong"')}
    assert "string" in argument_error["message"] and "number" in argument_error["message"]

    path.write_text(invalid)
    binary = Path(request.config.getoption("--tangi-bin")).resolve()
    result = subprocess.run(
        [binary, "check", path], cwd=tmp_path, capture_output=True, text=True, timeout=10,
    )
    assert result.returncode == 1
    output = re.sub(r"\x1b\[[0-9;]*m", "", result.stderr)
    assert argument_error["code"] in output
    assert argument_error["message"] in output

    lsp.send("textDocument/didChange", {
        "textDocument": {"uri": uri, "version": 4},
        "contentChanges": [{"text": valid}],
    }, notification=True)
    repaired = lsp.collect_notifications("textDocument/publishDiagnostics", uri=uri, timeout=10)
    assert repaired and not diag_errors(repaired[-1:])
    assert _foreign_editor_answer(lsp, uri, valid, "41") == initial


@pytest.mark.parametrize("expression, expected_errors", [
    ("sdk.fixed", 0),
    ("sdk.rest", 1),
    ("sdk", 1),
])
def test_plain_object_tuple_diagnostics_follow_member_demand(
    lsp, tmp_path, expression, expected_errors
):
    (tmp_path / "foreign.ts").write_text(
        "export declare const sdk: { fixed: readonly [string, number]; "
        "rest: [string, ...number[]] };\n"
    )
    source = (
        'import { sdk } from "./foreign"\n'
        f"export const value = {expression}\n"
    )
    errors = open_doc(lsp, (tmp_path / "main.tg").as_uri(), source).errors
    assert len(errors) == expected_errors, errors
    if expected_errors:
        assert errors[0]["code"] == "E059", errors
        assert "typed TypeScript wrapper" in errors[0]["message"], errors


def test_invalid_calls_keep_distinct_shadowed_binding_hover_types(lsp, tmp_path):
    target = _barrel(tmp_path)
    source = '''import { increment as local } from "./barrel"
fn first(): number {
    const local = 2
    local(1)
}
fn second(): string {
    const local: string = "two"
    local(1)
}
'''
    uri = (tmp_path / "shadowed_invalid_calls.tg").as_uri()
    diagnostics = open_doc(lsp, uri, source)
    assert diagnostics.errors, diagnostics
    for occurrence, expected, declaration_line in [(0, "2", 2), (1, "string", 6)]:
        position = at(source, "local(1)", nth=occurrence)
        hover = hover_text(lsp.hover(uri, *position))
        assert f"local: {expected}" in hover and "original(" not in hover, hover
        locations = def_locations(lsp.goto_definition(uri, *position))
        assert locations and all(location["uri"] == uri for location in locations), locations
        assert all(location["uri"] != target.as_uri() for location in locations), locations
        assert locations[0]["range"]["start"]["line"] == declaration_line, locations
