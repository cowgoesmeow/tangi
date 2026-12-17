"""Configured targets publish only affected source graphs and recover lookup changes."""

import json

import pytest

from .conftest import LspClient, diag_errors, open_and_diagnose


PUBLISH = "textDocument/publishDiagnostics"
GOOD = 'export let value() -> number = { 1 }\n'
BAD = 'export let value() -> string = { "bad" }\n'


@pytest.fixture
def lsp(request):
    client = LspClient(request.config.getoption("--floe-bin"))
    client.initialize()
    yield client
    client.shutdown()


def project(tmp_path):
    (tmp_path / "package.json").write_text('{"name":"target-invalidation"}')
    config = tmp_path / "floe.jsonc"
    config.write_text(json.dumps({"environments": {"server": "es", "client": "es"}}))
    return config


def watched(lsp, *events):
    lsp.send("workspace/didChangeWatchedFiles", {
        "changes": [{"uri": path.as_uri(), "type": kind} for path, kind in events]
    }, notification=True)


def published(lsp, uri):
    messages = lsp.collect_notifications(PUBLISH, uri=uri, timeout=5)
    assert messages, f"no updated diagnostics for {uri}"
    return diag_errors(messages[-1:])


@pytest.mark.parametrize("extension", ["fl", "ts"])
def test_server_dependency_edit_does_not_republish_client(lsp, tmp_path, extension):
    project(tmp_path)
    dep = tmp_path / f"dep.server.{extension}"
    dep.write_text(GOOD if extension == "fl" else "export function value(): number { return 1; }\n")
    server = (tmp_path / "main.server.fl").as_uri()
    client = (tmp_path / "main.client.fl").as_uri()
    source = 'import { value } from "./dep.server"\nexport let run() -> number = { value() }\n'
    assert not open_and_diagnose(lsp, server, source).errors
    assert not open_and_diagnose(lsp, client, GOOD).errors
    lsp.drain_notifications(PUBLISH)
    dep.write_text(BAD if extension == "fl" else 'export function value(): string { return "bad"; }\n')
    watched(lsp, (dep, 2))
    assert published(lsp, server)
    assert not lsp.collect_notifications(PUBLISH, uri=client, timeout=0.3)


def test_create_delete_and_rename_recover_missing_server_import(lsp, tmp_path):
    project(tmp_path)
    dep = tmp_path / "dep.server.fl"
    renamed = tmp_path / "old.server.fl"
    server = (tmp_path / "main.server.fl").as_uri()
    client = (tmp_path / "main.client.fl").as_uri()
    source = 'import { value } from "./dep.server"\nexport let run() -> number = { value() }\n'
    assert open_and_diagnose(lsp, server, source).errors
    assert not open_and_diagnose(lsp, client, GOOD).errors
    lsp.drain_notifications(PUBLISH)
    dep.write_text(GOOD)
    watched(lsp, (dep, 1))
    assert not published(lsp, server)
    assert not lsp.collect_notifications(PUBLISH, uri=client, timeout=0.3)
    dep.rename(renamed)
    watched(lsp, (dep, 3), (renamed, 1))
    assert published(lsp, server)
    renamed.rename(dep)
    watched(lsp, (renamed, 3), (dep, 1))
    assert not published(lsp, server)


def test_watched_disk_edit_keeps_open_dependency_overlay(lsp, tmp_path):
    project(tmp_path)
    dep = tmp_path / "dep.server.fl"
    dep.write_text(GOOD)
    server = (tmp_path / "main.server.fl").as_uri()
    assert not open_and_diagnose(lsp, dep.as_uri(), GOOD).errors
    source = 'import { value } from "./dep.server"\nexport let run() -> number = { value() }\n'
    assert not open_and_diagnose(lsp, server, source).errors
    lsp.drain_notifications(PUBLISH)
    dep.write_text(BAD)
    watched(lsp, (dep, 2))
    assert not published(lsp, server)


@pytest.mark.parametrize("filename", ["floe.jsonc", "base.jsonc", "package.json", "bun.lock", "globals.d.ts"])
def test_project_inputs_recover_unchanged_open_document(lsp, tmp_path, filename):
    config = project(tmp_path)
    base = tmp_path / "base.jsonc"
    base.write_text('{"runtime":"es","types":["./globals.d.ts"]}')
    declaration = tmp_path / "globals.d.ts"
    declaration.write_text("declare const ambientValue: number;\n")
    config.write_text('{"extends":"./base.jsonc"}')
    main = (tmp_path / "main.fl").as_uri()
    assert not open_and_diagnose(lsp, main, 'export let run() -> number = { ambientValue }\n').errors
    lsp.drain_notifications(PUBLISH)
    declaration.write_text("declare const ambientValue: string;\n")
    path = tmp_path / filename
    if filename == "bun.lock":
        path.write_text('{}')
    elif filename == "package.json":
        path.write_text('{"name":"target-invalidation","version":"2.0.0"}')
    watched(lsp, (path, 2))
    assert published(lsp, main)
