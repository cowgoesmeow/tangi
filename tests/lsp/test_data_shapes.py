"""Pure index signatures retain checked lookup semantics in the editor."""

import pytest

from .conftest import open_doc


@pytest.mark.parametrize("annotation,accepted", [
    ("{ [key: string]: number }", True),
    ("{ readonly [key: string]: number }", True),
    ("{ [key: number]: number }", False),
    ("{ [key: string]: number; named: number }", False),
])
def test_index_signature_record_lookup(lsp, tmp_path, annotation, accepted):
    (tmp_path / "foreign.ts").write_text(
        f"export declare const dictionary: {annotation};\n"
    )
    source = ('import { dictionary } from "./foreign"\n'
              'export fn lookup(key: string) { Record.get(dictionary, key) }\n')
    errors = open_doc(lsp, (tmp_path / "main.tg").as_uri(), source).errors
    if accepted:
        assert errors == [], errors
    else:
        assert any("Record" in error["message"] for error in errors), errors


def test_index_lookup_cannot_be_assumed_present(lsp, tmp_path):
    (tmp_path / "foreign.ts").write_text(
        "export const dictionary: { [key: string]: number } = { zero: 0 };\n"
    )
    source = ('import { dictionary } from "./foreign"\n'
              'export fn lookup(key: string): number { Record.get(dictionary, key) }\n')
    errors = open_doc(lsp, (tmp_path / "main.tg").as_uri(), source).errors
    assert any("number" in error["message"] for error in errors), errors


def test_readonly_catalog_contract_and_projections(lsp, tmp_path):
    source = '''struct PathDefinition { name: string, path: string }
#[satisfies(ReadonlyArray<PathDefinition>)]
export const paths = readonly [{ name: "home", path: "/" }]
export fn keys(): ["name", "path"] { Type.keys<PathDefinition>() }
export fn key(value: Type.Key<PathDefinition>): "name" | "path" { value }
export fn empty(): {} { {} }
export fn array(value: unknown): boolean { value is Array<unknown> }
'''
    errors = open_doc(lsp, (tmp_path / "catalog.tg").as_uri(), source).errors
    assert errors == [], errors


@pytest.mark.parametrize("source", [
    '''struct PathDefinition { name: string, path: string }
#[satisfies(ReadonlyArray<PathDefinition>)]
export const paths = readonly [{ name: "home", path: 3 }]
''',
    '''type Settings = { home: string }
export fn invalid(value: Settings["missing"]) { value }
''',
    'export fn invalid(value: unknown): boolean { value is Array<string> }\n',
])
def test_catalogs_reject_invalid_contracts_keys_and_element_evidence(lsp, tmp_path, source):
    errors = open_doc(lsp, (tmp_path / "invalid_catalog.tg").as_uri(), source).errors
    assert errors, errors


def test_inferred_native_slice_preserves_checked_element_types(lsp, tmp_path):
    source = '''export fn page(input: Array<number>, start: number, end: number): Array<number> {
    const sorted = Array.sort(input)
    sorted.slice(start, end)
}
export fn copy(input: ReadonlyArray<number>): Array<number> { input.slice(-2) }
'''
    errors = open_doc(lsp, (tmp_path / "slice.tg").as_uri(), source).errors
    assert errors == [], errors


def test_native_slice_rejects_non_numeric_bounds(lsp, tmp_path):
    source = 'export fn bad(input: Array<number>): Array<number> { input.slice("bad") }\n'
    errors = open_doc(lsp, (tmp_path / "bad_slice.tg").as_uri(), source).errors
    assert errors, errors
