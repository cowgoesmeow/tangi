"""Local renames preserve constructor and pattern field labels."""

from .conftest import at, open_and_diagnose
# Refactors consider every open buffer. Use the same per-test server as rename.
from .test_rename import apply_edits, edits_for, lsp


def test_constructor_and_pattern_local_rename(lsp, tmp_path):
    uri = (tmp_path / "main.fl").as_uri()
    source = ("struct Quote { bags: number }\n"
              "enum Shipment { Packed { bags: number }, Empty, }\n"
              "const bags = 2\n"
              "const quote = Quote { bags }\n"
              "export fn count(x: Shipment) { match x { Packed { bags } -> bags, Empty -> 0 } }\n")
    assert not open_and_diagnose(lsp, uri, source).errors
    line, col = at(source, "bags =")
    response = lsp.rename(uri, line, col, "bagCount")
    assert apply_edits(source, edits_for(response, uri)) == source.replace(
        "const bags =", "const bagCount ="
    ).replace("const quote = Quote { bags }", "const quote = Quote { bags: bagCount }")
    line, col = at(source, "Packed { bags }", offset=len("Packed { "))
    response = lsp.rename(uri, line, col, "bagCount")
    assert apply_edits(source, edits_for(response, uri)) == source.replace(
        "Packed { bags } -> bags", "Packed { bags: bagCount } -> bagCount"
    )


def test_constructor_import_alias_rename(lsp, tmp_path):
    dependency = tmp_path / "bags.fl"
    dependency.write_text("export const bags: number = 2\n")
    uri = (tmp_path / "main.fl").as_uri()
    source = ('import { bags as local } from "./bags"\n'
              'struct Quote { local: number }\n'
              'const quote = Quote { local }\n')
    assert not open_and_diagnose(lsp, uri, source).errors
    line, col = at(source, "local")
    response = lsp.rename(uri, line, col, "bagCount")
    assert dependency.as_uri() not in response["result"]["changes"]
    assert apply_edits(source, edits_for(response, uri)) == source.replace(
        "bags as local", "bags as bagCount"
    ).replace("Quote { local }", "Quote { local: bagCount }")


def test_named_call_pun_keeps_the_parameter_label(lsp, tmp_path):
    uri = (tmp_path / "call.fl").as_uri()
    source = ("fn count(bags: number): number { bags }\n"
              "const bags = 2\n"
              "export const result = count(bags:)\n")
    assert not open_and_diagnose(lsp, uri, source).errors
    line, col = at(source, "bags =")
    response = lsp.rename(uri, line, col, "bagCount")
    assert apply_edits(source, edits_for(response, uri)) == source.replace(
        "const bags =", "const bagCount ="
    ).replace("count(bags:)", "count(bags: bagCount)")


def test_constructor_colon_shorthand_rename(lsp, tmp_path):
    uri = (tmp_path / "colon.fl").as_uri()
    source = ("struct Quote { bags: number }\n"
              "const bags = 2\n"
              "const quote = Quote { bags: }\n")
    assert not open_and_diagnose(lsp, uri, source).errors
    line, col = at(source, "bags =")
    response = lsp.rename(uri, line, col, "bagCount")
    assert apply_edits(source, edits_for(response, uri)) == (
        "struct Quote { bags: number }\n"
        "const bagCount = 2\n"
        "const quote = Quote { bags: bagCount }\n"
    )
    line, col = at(source, "bags: }")
    response = lsp.rename(uri, line, col, "bagCount")
    assert apply_edits(source, edits_for(response, uri)) == (
        "struct Quote { bags: number }\n"
        "const bagCount = 2\n"
        "const quote = Quote { bags: bagCount }\n"
    )
