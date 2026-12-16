"""Each invalidation must publish a new answer for the unchanged importer."""

from pathlib import Path

import pytest

from .conftest import LspClient, diag_errors, open_and_diagnose


@pytest.fixture
def lsp(request):
    # Foreign invalidations deliberately refresh every open project.
    client = LspClient(request.config.getoption("--floe-bin"))
    client.initialize()
    yield client
    client.shutdown()


GOOD = 'export let value() -> number = { 1 }\n'
BAD = 'export let value() -> string = { "s" }\n'
MAIN = 'import { value } from "./dep"\nexport let run() -> number = { value() }\n'


def errors(lsp, uri):
    messages = lsp.collect_notifications("textDocument/publishDiagnostics", uri=uri, timeout=10)
    assert messages, f"no updated diagnostics for {uri}"
    return diag_errors(messages[-1:])


def watched(lsp, path, kind=2):
    lsp.send("workspace/didChangeWatchedFiles", {
        "changes": [{"uri": path.as_uri(), "type": kind}]
    }, notification=True)


def test_open_change_close_and_disk_changes_recheck_the_importer(lsp, tmp_path):
    dep = tmp_path / "dep.fl"
    dep.write_text(GOOD)
    main = (tmp_path / "main.fl").as_uri()
    assert not open_and_diagnose(lsp, main, MAIN).errors
    lsp.open_doc(dep.as_uri(), BAD)
    expected = errors(lsp, main)
    assert expected
    for version, text in [(3, GOOD), (2, BAD)]:
        lsp.send("textDocument/didChange", {
            "textDocument": {"uri": dep.as_uri(), "version": version},
            "contentChanges": [{"text": text}],
        }, notification=True)
    assert not errors(lsp, main)
    dep.write_text(BAD)
    lsp.send("textDocument/didClose", {"textDocument": {"uri": dep.as_uri()}}, notification=True)
    assert errors(lsp, main) == expected
    dep.unlink()
    watched(lsp, dep, 3)
    assert any("cannot find module" in error["message"] for error in errors(lsp, main))
    dep.write_text(GOOD)
    watched(lsp, dep, 1)
    assert not errors(lsp, main)
    lsp.send("textDocument/didClose", {"textDocument": {"uri": main}}, notification=True)


def test_react_19_jsx_signature_keeps_hook_types(lsp, tmp_path):
    root = Path(__file__).resolve().parents[2]
    (tmp_path / "node_modules").symlink_to(root / "node_modules", target_is_directory=True)
    source = (root / "crates/floe-cli/src/scaffold/FloeCounter.fl").read_text()
    diagnostics = open_and_diagnose(lsp, (tmp_path / "FloeCounter.fl").as_uri(), source)
    assert not diagnostics.all, diagnostics.all


def test_watched_foreign_declaration_replaces_prior_diagnostics(lsp, tmp_path):
    lib = tmp_path / "lib.d.ts"
    main = (tmp_path / "app.fl").as_uri()
    source = 'import trusted { twice } from "./lib"\nexport let run() -> number = { twice(1) }\n'
    lib.write_text("export declare function twice(n: number): number;")
    assert not open_and_diagnose(lsp, main, source).errors
    lib.write_text("export declare function twice(n: string): number;")
    watched(lsp, lib)
    assert any(error["code"] == "TS2345" for error in errors(lsp, main))
    lib.write_text("export declare function twice(n: number): number;")
    watched(lsp, lib)
    assert not errors(lsp, main)
    lsp.send("textDocument/didClose", {"textDocument": {"uri": main}}, notification=True)


def test_awaited_local_generic_rejects_result_pipe_on_plain_payload(lsp, tmp_path):
    (tmp_path / "sdk.ts").write_text(
        "export type Feed<T> = AsyncIterator<T>;\n"
        "export declare function readNext<T>(feed: Feed<T>): Promise<T>;\n"
    )
    source = '''import { Feed, readNext } from "./sdk"
type Delta = { text: string }
let message(error: Error) -> string = { error.message }
export async let advance(feed: Feed<Delta>) -> Result<string, string> = {
    let _delta = readNext(feed) |> await |> Result.mapErr(message)?
    Ok("done")
}'''
    diagnostics = open_and_diagnose(lsp, (tmp_path / "chat.fl").as_uri(), source).errors
    assert len(diagnostics) == 1, diagnostics
    error = diagnostics[0]
    assert error["range"]["start"]["line"] == 4
    assert "Result.mapErr" in error["message"] and "Delta" in error["message"]


def test_diagnostic_utf16_range_after_astral_character(lsp, tmp_path):
    source = 'let result = ["\U0001f600", missing]\n'
    diagnostics = open_and_diagnose(lsp, (tmp_path / "unicode.fl").as_uri(), source)
    error = next(d for d in diagnostics.errors if "missing" in d["message"])
    start = len(source[:source.index("missing")].encode("utf-16-le")) // 2
    assert error["range"] == {"start": {"line": 0, "character": start},
                              "end": {"line": 0, "character": start + len("missing")}}


@pytest.mark.parametrize("argument, bad_argument", [('"ok"', False), ("1", True)])
def test_local_ts_default_reexport_infers_scoped_generics_and_callbacks(
    lsp, tmp_path, argument, bad_argument
):
    (tmp_path / "lib.ts").write_text(
        "export interface Box<T> { value: T }\n"
        "export function Box<T>(value: T): Box<T> { return { value }; }\n"
        "export default function create<T>(value: T): Box<T> { return Box(value); }\n"
        "export function map<T, U>(box: Box<T>, fn: (value: T) => U): Box<U> {\n"
        "    return Box(fn(box.value));\n"
        "}\n"
        "export function text(box: Box<string>): string { return box.value; }\n"
    )
    (tmp_path / "index.ts").write_text(
        "export { default, Box, map, text } from './lib';\n"
    )
    source = '''import create from "./index"
import { Box, map, text } from "./index"
let wrap<T>(value: T) -> Box<T> = { create(value) }
export let numberValue() -> number = {
    map(wrap(41), (value) -> Box(value + 1)).value.value
}
export let stringValue() -> string = { text(Box(ARGUMENT)) }
'''.replace("ARGUMENT", argument)
    diagnostics = open_and_diagnose(
        lsp, (tmp_path / "main.fl").as_uri(), source
    ).errors
    if bad_argument:
        assert len(diagnostics) == 1, diagnostics
        error = diagnostics[0]
        assert error["code"] == "TS2345", error
        assert error["range"]["start"]["line"] == 6, error
        assert "number" in error["message"] and "string" in error["message"], error
    else:
        assert not diagnostics, diagnostics
