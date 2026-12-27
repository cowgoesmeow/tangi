"""Each invalidation must publish a new answer for the unchanged importer."""

import json
import re
import subprocess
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


GOOD = 'export fn value(): number { 1 }\n'
BAD = 'export fn value(): string { "s" }\n'
MAIN = 'import { value } from "./dep"\nexport fn run(): number { value() }\n'
VALUE_COLUMN = MAIN.splitlines()[1].index("value()")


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
    missing = errors(lsp, main)
    assert any(e["code"] == "TS2307" and "./dep" in e["message"] for e in missing), missing
    dep.write_text(GOOD)
    watched(lsp, dep, 1)
    assert not errors(lsp, main)
    lsp.send("textDocument/didClose", {"textDocument": {"uri": main}}, notification=True)


def test_react_19_jsx_signature_keeps_hook_types(lsp, tmp_path):
    root = Path(__file__).resolve().parents[2]
    (tmp_path / "node_modules").symlink_to(root / "node_modules", target_is_directory=True)
    source = (root / "tests/lsp/fixtures/FloeCounter.fl").read_text()
    diagnostics = open_and_diagnose(lsp, (tmp_path / "FloeCounter.fl").as_uri(), source)
    assert not diagnostics.all, diagnostics.all


def test_watched_foreign_declaration_replaces_prior_diagnostics(lsp, tmp_path):
    lib = tmp_path / "lib.d.ts"
    main = (tmp_path / "app.fl").as_uri()
    source = 'import trusted { twice } from "./lib"\nexport fn run(): number { twice(1) }\n'
    lib.write_text("export declare function twice(n: number): number;")
    assert not open_and_diagnose(lsp, main, source).errors
    lib.write_text("export declare function twice(n: string): number;")
    watched(lsp, lib)
    assert any(error["code"] == "TS2345" for error in errors(lsp, main))
    lib.write_text("export declare function twice(n: number): number;")
    watched(lsp, lib)
    assert not errors(lsp, main)
    lsp.send("textDocument/didClose", {"textDocument": {"uri": main}}, notification=True)


SEMANTIC_EDITS = json.loads(
    (Path(__file__).resolve().parents[2] / "crates/floe-cli/tests/fixtures/semantic_edits.json").read_text()
)


@pytest.mark.parametrize("body", SEMANTIC_EDITS.values(), ids=SEMANTIC_EDITS.keys())
def test_semantic_dependency_overlay_save_and_repair(lsp, request, tmp_path, body):
    dep = tmp_path / "dep.fl"
    main = tmp_path / "main.fl"
    source = f'import {{ value }} from "./dep"\n{body}\n'
    dep.write_text("export fn value(): boolean { true }\n")
    main.write_text(source)
    uri = main.as_uri()
    assert not open_and_diagnose(lsp, uri, source).errors

    def saved_errors():
        result = subprocess.run(
            [request.config.getoption("--floe-bin"), "check", str(main), "--diagnostics-json"],
            capture_output=True, text=True,
        )
        reports = [json.loads(line) for line in result.stderr.splitlines() if line.startswith("{")]
        failures = sorted((d["code"], d["line"], d["column"]) for d in reports if d["severity"] == "Error")
        assert result.returncode == int(bool(failures)), result.stderr
        return failures

    def editor_errors():
        # ASCII fixtures: one-based CLI byte columns equal UTF-16 offsets plus one.
        return sorted((d["code"], d["range"]["start"]["line"] + 1,
                       d["range"]["start"]["character"] + 1) for d in errors(lsp, uri))

    invalid = "export fn value(): number { 1 }\n"
    lsp.open_doc(dep.as_uri(), invalid)
    overlay = editor_errors()
    assert overlay and not saved_errors()
    dep.write_text(invalid)
    lsp.send("textDocument/didSave", {"textDocument": {"uri": dep.as_uri()}}, notification=True)
    lsp.send("textDocument/didClose", {"textDocument": {"uri": dep.as_uri()}}, notification=True)
    assert editor_errors() == saved_errors() == overlay
    dep.write_text("export fn value(): boolean { false }\n")
    watched(lsp, dep)
    assert editor_errors() == saved_errors() == []


def test_foreign_dependency_change_preserves_cli_editor_diagnostic_parity(lsp, request, tmp_path):
    lib = tmp_path / "lib.d.ts"
    path = tmp_path / "app.fl"
    uri = path.as_uri()
    source = 'import trusted { twice } from "./lib"\nexport fn run(): number { twice(1) }\n'
    path.write_text(source)
    binary = request.config.getoption("--floe-bin")
    for iteration, (parameter, valid) in enumerate([("number", True), ("string", False), ("number", True)]):
        lib.write_text(f"export declare function twice(n: {parameter}): number;")
        if iteration == 0:
            diagnostics = open_and_diagnose(lsp, uri, source).errors
        else:
            watched(lsp, lib)
            diagnostics = errors(lsp, uri)
        cli = subprocess.run([binary, "check", str(path)], capture_output=True, text=True)
        assert (cli.returncode == 0) == valid, cli.stderr
        assert bool(diagnostics) != valid, diagnostics
        if not valid:
            diagnostic = next(d for d in diagnostics if d["code"] == "TS2345")
            assert "number" in diagnostic["message"] and "string" in diagnostic["message"]
            assert "TS2345" in cli.stderr
            assert "number" in cli.stderr and "string" in cli.stderr
            assert diagnostic["range"]["start"]["line"] == 1
            assert diagnostic["range"]["start"]["character"] == source.splitlines()[1].index("1)")
    assert path.read_text() == source


def test_awaited_local_generic_rejects_result_pipe_on_plain_payload(lsp, tmp_path):
    (tmp_path / "sdk.ts").write_text(
        "export type Feed<T> = AsyncIterator<T>;\n"
        "export declare function readNext<T>(feed: Feed<T>): Promise<T>;\n"
    )
    source = '''import { Feed, readNext } from "./sdk"
type Delta = { text: string }
fn message(error: Error): string { error.message }
export async fn advance(feed: Feed<Delta>): Result<string, string> {
    const _delta = readNext(feed) |> await |> Result.mapErr(message)?
    Ok("done")
}'''
    diagnostics = open_and_diagnose(lsp, (tmp_path / "chat.fl").as_uri(), source).errors
    assert len(diagnostics) == 1, diagnostics
    error = diagnostics[0]
    assert error["range"]["start"]["line"] == 4
    assert "Result.mapErr" in error["message"] and "Delta" in error["message"]


def test_diagnostic_utf16_range_after_astral_character(lsp, tmp_path):
    source = 'const result = ["\U0001f600", missing]\n'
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
fn wrap<T>(value: T): Box<T> { create(value) }
export fn numberValue(): number {
    map(wrap(41), (value) => Box(value + 1)).value.value
}
export fn stringValue(): string { text(Box(ARGUMENT)) }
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


def workspace_package(tmp_path, extension="fl"):
    """A real Bun-style link, with deliberately stale published declarations."""
    app = tmp_path / "packages" / "app"
    package = tmp_path / "packages" / "shared"
    app.mkdir(parents=True)
    (package / "src").mkdir(parents=True)
    (package / "dist").mkdir()
    (tmp_path / "package.json").write_text(json.dumps({
        "private": True, "workspaces": ["packages/*"],
    }))
    (app / "package.json").write_text('{"name":"app"}')
    (app / "node_modules" / "@demo").mkdir(parents=True)
    (app / "node_modules" / "@demo" / "shared").symlink_to(
        package, target_is_directory=True,
    )
    manifest = package / "package.json"
    manifest.write_text(json.dumps({
        "name": "@demo/shared",
        "exports": {
            ".": {"floe": f"./src/index.{extension}",
                  "types": "./dist/index.d.ts", "import": "./dist/index.js"},
            "./extra": {"source": f"./src/index.{extension}",
                        "types": "./dist/index.d.ts", "import": "./dist/index.js"},
        },
    }))
    (package / "dist" / "index.d.ts").write_text(
        "export declare function value(): string;\n"
    )
    return app, package, manifest


def definition_uri(lsp, uri, line, char):
    response = lsp.goto_definition(uri, line, char)
    assert response and "error" not in response, response
    result = response["result"]
    assert result, response
    if isinstance(result, list):
        result = result[0]
    return result.get("uri", result.get("targetUri"))


@pytest.mark.parametrize("specifier", ["@demo/shared", "@demo/shared/extra"])
def test_workspace_floe_navigation_and_sibling_source_lifecycle(lsp, tmp_path, specifier):
    app, package, _ = workspace_package(tmp_path)
    dep = package / "src" / "index.fl"
    dep.write_text(GOOD)
    source = MAIN.replace("./dep", specifier)
    main = (app / "main.fl").as_uri()
    assert not open_and_diagnose(lsp, main, source).errors
    assert definition_uri(lsp, main, 0, source.index(specifier) + 2) == dep.as_uri()
    assert definition_uri(lsp, main, 1, VALUE_COLUMN) == dep.as_uri()

    lsp.open_doc(dep.as_uri(), BAD)
    assert errors(lsp, main)
    lsp.send("textDocument/didClose", {
        "textDocument": {"uri": dep.as_uri()},
    }, notification=True)
    assert not errors(lsp, main)
    dep.write_text(BAD)
    watched(lsp, dep)
    assert errors(lsp, main)
    dep.unlink()
    watched(lsp, dep, 3)
    assert errors(lsp, main)
    dep.write_text(GOOD)
    watched(lsp, dep, 1)
    assert not errors(lsp, main)


def test_workspace_manifest_retargets_live_source_and_recovers_after_deletion(lsp, tmp_path):
    app, package, manifest = workspace_package(tmp_path)
    first = package / "src" / "index.fl"
    second = package / "src" / "other.fl"
    first.write_text(GOOD)
    second.write_text(BAD)
    source = MAIN.replace("./dep", "@demo/shared")
    main = (app / "main.fl").as_uri()
    assert not open_and_diagnose(lsp, main, source).errors
    original = manifest.read_text()
    manifest.write_text(original.replace("./src/index.fl", "./src/other.fl"))
    watched(lsp, manifest)
    assert errors(lsp, main)
    assert definition_uri(lsp, main, 1, VALUE_COLUMN) == second.as_uri()
    manifest.unlink()
    watched(lsp, manifest, 3)
    assert errors(lsp, main)
    manifest.write_text(original)
    watched(lsp, manifest, 1)
    assert not errors(lsp, main)
    assert definition_uri(lsp, main, 1, VALUE_COLUMN) == first.as_uri()


@pytest.mark.parametrize("result", ["any", "unknown"])
def test_opaque_workspace_initializer_requires_validation(lsp, tmp_path, result):
    app, package, _ = workspace_package(tmp_path, "ts")
    dep = package / "src/index.ts"
    dep.write_text(f"export function value(): {result} {{ return 1; }}\n")
    main = (app / "main.fl").as_uri()
    source = 'import trusted { value } from "@demo/shared"\nexport const answer = value()\n'
    diagnostics = open_and_diagnose(lsp, main, source).errors
    [error] = [d for d in diagnostics if d["code"] == "E059"]
    assert "typed wrapper" in error["message"]
    assert error["range"] == {"start": {"line": 1, "character": 22},
                              "end": {"line": 1, "character": 29}}
    dep.write_text("export function value(): number { return 1; }\n")
    watched(lsp, dep)
    assert not errors(lsp, main)


def test_component_ref_is_checked_at_the_floe_attribute(lsp, tmp_path):
    (tmp_path / "sdk.ts").write_text(
        'export function Panel(props: { ref: { current: number } }) { return null; }\n'
    )
    source = ('import trusted { Panel } from "./sdk"\n'
              'export fn view(): JSX.Element { <Panel ref={"bad"} /> }\n')
    main = (tmp_path / "view.fl").as_uri()
    diagnostics = open_and_diagnose(lsp, main, source).errors
    [error] = [d for d in diagnostics if d["code"] == "TS2322"]
    start = source.splitlines()[1].index("ref=")
    assert error["range"] == {"start": {"line": 1, "character": start},
                              "end": {"line": 1, "character": start + len('ref={"bad"}')}}


@pytest.mark.parametrize("extension", ["ts", "tsx"])
def test_workspace_typescript_navigation_and_sibling_invalidation(lsp, tmp_path, extension):
    app, package, _ = workspace_package(tmp_path, extension)
    dep = package / "src" / f"index.{extension}"
    good = "export function value(): number { return 1; }\n"
    dep.write_text(good)
    source = ('import trusted { value } from "@demo/shared"\n'
              'export fn run(): number { value() }\n')
    main = (app / "main.fl").as_uri()
    assert not open_and_diagnose(lsp, main, source).errors
    assert definition_uri(lsp, main, 0, source.index("@demo/shared") + 2) == dep.as_uri()
    assert definition_uri(lsp, main, 1, VALUE_COLUMN) == dep.as_uri()
    dep.write_text("export function value(): string { return 'bad'; }\n")
    watched(lsp, dep)
    assert errors(lsp, main)
    dep.unlink()
    watched(lsp, dep, 3)
    assert errors(lsp, main)
    dep.write_text(good)
    watched(lsp, dep, 1)
    assert not errors(lsp, main)


def test_workspace_alias_config_changes_and_deletion_recheck_importer(lsp, tmp_path):
    app, package, _ = workspace_package(tmp_path)
    good = package / "src" / "index.fl"
    bad = package / "src" / "bad.fl"
    good.write_text(GOOD)
    bad.write_text(BAD)
    config = app / "tsconfig.json"
    def configure(target):
        config.write_text(json.dumps({
            "compilerOptions": {"paths": {"#shared": [target]}},
        }))
    configure("../shared/src/index.fl")
    source = MAIN.replace("./dep", "#shared")
    main = (app / "main.fl").as_uri()
    assert not open_and_diagnose(lsp, main, source).errors
    assert definition_uri(lsp, main, 1, VALUE_COLUMN) == good.as_uri()
    configure("../shared/src/bad.fl")
    watched(lsp, config)
    assert errors(lsp, main)
    assert definition_uri(lsp, main, 1, VALUE_COLUMN) == bad.as_uri()
    config.unlink()
    watched(lsp, config, 3)
    assert errors(lsp, main)
    configure("../shared/src/index.fl")
    watched(lsp, config, 1)
    assert not errors(lsp, main)


def test_jsonc_changes_recheck_shared_buffers_without_cross_target_leaks(lsp, tmp_path):
    base = tmp_path / "base.jsonc"
    base.write_text('{"environments":{"web":"browser","lib":"es"}}')
    (tmp_path / "floe.jsonc").write_text('{\n// Inherit the targets.\n"extends":"./base.jsonc",\n}')
    source = "export fn title(): string { document.title }"
    web = (tmp_path / "title.web.fl").as_uri()
    shared = (tmp_path / "title.fl").as_uri()
    assert not open_and_diagnose(lsp, web, source).errors
    diagnostics = open_and_diagnose(lsp, shared, source).errors
    assert any("lib" in d["message"] and "document" in d["message"] for d in diagnostics)
    base.write_text('{"environments":{"web":"browser","lib":"browser"}}')
    watched(lsp, base)
    assert not errors(lsp, shared)


def test_rejected_watch_registration_refreshes_declarations_on_edit(request, tmp_path):
    app, _, _ = workspace_package(tmp_path)
    client = LspClient(request.config.getoption("--floe-bin"))
    try:
        message = client.send("initialize", {
            "rootUri": app.as_uri(),
            "capabilities": {"workspace": {"didChangeWatchedFiles": {"dynamicRegistration": True}}},
        })
        assert client.wait_response(message)
        client.send("initialized", {}, notification=True)
        registration, = client.collect_notifications("client/registerCapability")
        watchers = registration["params"]["registrations"][0]["registerOptions"]["watchers"]
        assert all(isinstance(w["globPattern"], str) for w in watchers)
        client.respond(registration["id"], error={"code": -32603, "message": "watch limit"})
        logs = client.collect_notifications("window/logMessage")
        assert any("next edit" in log["params"]["message"] for log in logs)

        lib = app / "lib.d.ts"
        uri = (app / "main.fl").as_uri()
        source = 'import trusted { twice } from "./lib"\nexport fn run(): number { twice(1) }\n'
        lib.write_text("export declare function twice(n: number): number;")
        assert not open_and_diagnose(client, uri, source).errors
        for version, ty in [(2, "string"), (3, "number")]:
            lib.write_text(f"export declare function twice(n: {ty}): number;")
            client.send("textDocument/didChange", {
                "textDocument": {"uri": uri, "version": version},
                "contentChanges": [{"text": source + f"// edit {version}"}],
            }, notification=True)
            assert [d["code"] for d in errors(client, uri)] == (["TS2345"] if ty == "string" else [])
    finally:
        client.shutdown()


def test_workspace_watch_registration_includes_sibling_packages(request, tmp_path):
    app, _, _ = workspace_package(tmp_path)
    client = LspClient(request.config.getoption("--floe-bin"))
    try:
        message = client.send("initialize", {
            "rootUri": app.as_uri(),
            "capabilities": {
                "workspace": {"didChangeWatchedFiles": {
                    "dynamicRegistration": True, "relativePatternSupport": True,
                }},
            },
        })
        assert client.wait_response(message)
        client.send("initialized", {}, notification=True)
        registrations = client.collect_notifications("client/registerCapability")
        assert registrations
        registration = registrations[-1]
        client.respond(registration["id"])
        watchers = registration["params"]["registrations"][0]["registerOptions"]["watchers"]
        assert any(
            isinstance(watcher["globPattern"], dict)
            and watcher["globPattern"]["baseUri"] == tmp_path.as_uri()
            and "fl" in watcher["globPattern"]["pattern"]
            and "jsonc" in watcher["globPattern"]["pattern"]
            for watcher in watchers
        ), watchers
    finally:
        client.shutdown()


def test_unicode_diagnostics_agree_with_cli_and_recover_on_unsaved_edits(lsp, tmp_path, request):
    path = tmp_path / "unicode.fl"
    uri = path.as_uri()
    bad = 'const result = ["𝄞", missing]\n'
    path.write_text(bad)
    binary = Path(request.config.getoption("--floe-bin")).resolve()
    result = subprocess.run([binary, "check", path], cwd=tmp_path, capture_output=True, text=True)
    assert result.returncode == 1
    output = re.sub(r"\x1b\[[0-9;]*m", "", result.stderr)
    diagnostics = open_and_diagnose(lsp, uri, bad).errors
    error = next(d for d in diagnostics if "missing" in d["message"])
    headline, help_text = error["message"].split("\nhelp: ", 1)
    assert headline in output
    assert help_text in output
    assert f"unicode.fl:1:{bad.index('missing') + 1}" in output
    start = len(bad.split("missing")[0].encode("utf-16-le")) // 2
    assert error["range"]["start"] == {"line": 0, "character": start}
    for version, text, failed in [(2, 'const result = [', True), (3, 'const result = ["𝄞"]\n', False)]:
        lsp.send("textDocument/didChange", {
            "textDocument": {"uri": uri, "version": version},
            "contentChanges": [{"text": text}],
        }, notification=True)
        assert bool(errors(lsp, uri)) == failed
    assert path.read_text() == bad


def test_import_definition_ignores_comments_prefixes_and_nested_bindings(lsp, tmp_path):
    path = tmp_path / "dep.fl"
    path.write_text('// export const value\nexport fn valueExtra(): number {\n    const value = 2\n    value\n}\n' + GOOD)
    uri = (tmp_path / "main.fl").as_uri()
    assert not open_and_diagnose(lsp, uri, MAIN).errors
    location = lsp.goto_definition(uri, 1, VALUE_COLUMN)["result"]
    assert location["uri"] == path.as_uri()
    assert location["range"] == {"start": {"line": 5, "character": 10},
                                 "end": {"line": 5, "character": 15}}


@pytest.mark.parametrize("declaration", [
    'export const states: Map<string, string> = new Map([["ready", "yes"]]);',
    'export const states = new Map([["ready", "yes"]]);',
])
def test_imported_standard_map_identity_and_dependency_updates(lsp, tmp_path, declaration):
    dep = tmp_path / "states.ts"
    dep.write_text(declaration)
    main = (tmp_path / "main.fl").as_uri()
    source = '''import { states } from "./states"
export fn lookup(key: string): Option<string> { Map.get(states, key) }
export fn present(key: string): boolean { Map.has(states, key) }
export fn method(key: string): Option<string> { states.get(key) }
'''
    assert not open_and_diagnose(lsp, main, source).errors
    for replacement in [
        'export const states: Map<number, string> = new Map();',
        'export const states: Map<string, number> = new Map();',
        'export const states: ReadonlyMap<string, string> = new Map();',
        'export const states = { get: (key: string) => key, has: (key: string) => true };',
        'interface Map<K, V> { get(key: K): V; has(key: K): boolean } export declare const states: Map<string, string>;',
    ]:
        dep.write_text(replacement)
        watched(lsp, dep)
        diagnostics = errors(lsp, main)
        assert diagnostics, replacement
        assert any(d["range"]["start"]["line"] in (1, 2) for d in diagnostics), diagnostics
    dep.write_text(declaration)
    watched(lsp, dep)
    assert not errors(lsp, main)


@pytest.mark.parametrize("key,value", [
    ('"ready" | "pending"', '"yes" | "no"'),
    ('"ready"', '"yes"'),
])
def test_imported_literal_map_supports_stdlib_and_aliased_native_calls(lsp, tmp_path, key, value):
    (tmp_path / "states.ts").write_text(
        f'export const states = new Map<{key}, {value}>();'
    )
    source = '''import { states } from "./states"
const local = states
export fn direct(): boolean { Map.has(states, "ready") }
export fn piped(): boolean { states |> Map.has("ready") }
export fn update() { states |> Map.set("ready", "yes") }
export fn method() { local.get("ready") }
export fn nativeSet() { local.set("ready", "yes") }
'''
    assert not open_and_diagnose(lsp, (tmp_path / "main.fl").as_uri(), source).errors


@pytest.mark.parametrize("key,value,body", [
    ("string | null", "number", 'export fn bad(key: Option<string>): boolean { Map.has(states, key) }'),
    ("string | null | undefined", "number", 'export fn bad(key: Option<string>): boolean { states |> Map.has(key) }'),
    ("string", "string | null", 'export fn bad(value: Option<string>) { Map.set(states, "ready", value) }'),
])
def test_imported_nullable_map_is_not_a_lossy_floe_map(lsp, tmp_path, key, value, body):
    (tmp_path / "states.ts").write_text(
        f'type Aliased = Map<{key}, {value}>; export const states: Aliased = new Map();'
    )
    source = f'import {{ states }} from "./states"\n{body}\n'
    diagnostics = open_and_diagnose(lsp, (tmp_path / "main.fl").as_uri(), source).errors
    assert diagnostics
    assert any(d["range"]["start"]["line"] == 1 for d in diagnostics), diagnostics


@pytest.mark.parametrize("body", [
    'export fn bad() { wide |> Map.merge(narrow, _) }',
    'fn mutate(map: Map<string, string>) { map.set("ready", "maybe") }\nexport fn bad() { mutate(values) }',
    'fn mutate(map: Map<string, string>) { map.set("ready", "maybe") }\nexport fn bad() { values |> mutate }',
])
def test_imported_mutable_map_rejects_widened_aliases_and_nested_pipe_constraints(lsp, tmp_path, body):
    (tmp_path / "states.ts").write_text('''
export const narrow = new Map<"ready" | "pending", number>();
export const wide = new Map<string, number>();
export const values = new Map<string, "yes" | "no">();
''')
    names = "narrow, wide" if "merge" in body else "values"
    source = f'import {{ {names} }} from "./states"\n{body}\n'
    diagnostics = open_and_diagnose(lsp, (tmp_path / "main.fl").as_uri(), source).errors
    assert any(d["code"] == "E001" for d in diagnostics), diagnostics
