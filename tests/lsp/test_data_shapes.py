"""Pure index signatures retain checked lookup semantics in the editor."""

import pytest

from .conftest import open_doc


@pytest.mark.parametrize("annotation,accepted", [
    ("{ [key: string]: number }", True),
    ("{ readonly [key: string]: number }", False),
    ("{ [key: number]: number }", False),
    ("{ [key: string]: number; named: number }", False),
])
def test_index_signature_record_lookup(lsp, tmp_path, annotation, accepted):
    (tmp_path / "foreign.ts").write_text(
        f"export declare const dictionary: {annotation};\n"
    )
    source = ('import trusted { dictionary } from "./foreign"\n'
              'export fn lookup(key: string) { Record.get(dictionary, key) }\n')
    errors = open_doc(lsp, (tmp_path / "main.fl").as_uri(), source).errors
    if accepted:
        assert errors == [], errors
    else:
        assert any("Record" in error["message"] for error in errors), errors


def test_index_lookup_cannot_be_assumed_present(lsp, tmp_path):
    (tmp_path / "foreign.ts").write_text(
        "export const dictionary: { [key: string]: number } = { zero: 0 };\n"
    )
    source = ('import trusted { dictionary } from "./foreign"\n'
              'export fn lookup(key: string): number { Record.get(dictionary, key) }\n')
    errors = open_doc(lsp, (tmp_path / "main.fl").as_uri(), source).errors
    assert any("number" in error["message"] for error in errors), errors
