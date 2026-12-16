"""Structural TypeScript navigation and generic editor signatures."""

import pytest

from .conftest import at, def_locations, hover_text, open_doc


def _project(lsp, tmp_path, declaration, expression='identity<string>("a", "b")'):
    target = tmp_path / "foreign.ts"
    target.write_text(declaration)
    source = 'import { identity as local } from "./foreign"\nlet value = ' + expression.replace("identity", "local") + '\n'
    uri = (tmp_path / "main.fl").as_uri()
    open_doc(lsp, uri, source)
    return uri, source, target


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
    source = 'import { identity } from "./foreign"\nlet value = identity(1)\n'
    uri = (tmp_path / 'main.fl').as_uri()
    open_doc(lsp, uri, source)
    locations = def_locations(lsp.goto_definition(uri, *at(source, 'identity', nth=1)))
    assert locations == [{'uri': target.as_uri(), 'range': {
        'start': {'line': 2, 'character': 2},
        'end': {'line': 2, 'character': 10},
    }}]
    text = hover_text(lsp.hover(uri, *at(source, 'identity', nth=1)))
    assert 'identity<T>(value: T): T' in text
    assert 'Generic declaration.' in text


def test_missing_export_does_not_jump_to_file_top(lsp, tmp_path):
    uri, source, _ = _project(lsp, tmp_path, 'export function identityExtra() {}\n', 'identity(1)')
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
    source = 'import { count as total } from "./foreign"\nlet value = total\n'
    uri = (tmp_path / "main.fl").as_uri()
    open_doc(lsp, uri, source)
    for occurrence in (0, 1):
        text = hover_text(lsp.hover(uri, *at(source, "total", nth=occurrence)))
        assert f"count = {literal}" in text
        assert f"total: {inferred}" in text
        assert "Current count." in text


def test_annotated_constant_hover_preserves_type_and_value(lsp, tmp_path):
    target = tmp_path / "foreign.ts"
    target.write_text('export const label: string = "ready";\n')
    source = 'import { label } from "./foreign"\nlet value = label\n'
    uri = (tmp_path / "main.fl").as_uri()
    open_doc(lsp, uri, source)
    text = hover_text(lsp.hover(uri, *at(source, "label", nth=1)))
    assert 'label: string = "ready"' in text
    assert "label: string" in text
