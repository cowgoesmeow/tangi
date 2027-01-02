"""Native aliases preserve specialization, symbol origins and absence diagnostics."""

import pytest

from .conftest import (
    LspClient, at, completion_labels, def_locations, diag_errors, hover_text, open_doc,
)


@pytest.fixture
def lsp(request):
    client = LspClient(request.config.getoption("--tangi-bin"))
    client.initialize()
    yield client
    client.shutdown()


def _project(tmp_path):
    model = tmp_path / "model.tg"
    model.write_text(
        'export type State = "accepted" | "rejected"\n'
        'export type Boss<T> = { id: T, completed: boolean }\n'
        'export type Progress<T> = Boss<T> & { missingUserIds: Array<string> }\n'
    )
    (tmp_path / "barrel.tg").write_text(
        'import { Progress as Forwarded } from "./model"\n'
        'export { Progress as Forwarded, State } from "./model"\n'
        'export fn pass(value: Forwarded<string>): Forwarded<string> { value }\n'
    )
    return model


def test_generic_intersection_through_import_and_reexport_has_hover_and_members(lsp, tmp_path):
    _project(tmp_path)
    source = (
        'import { Forwarded, State } from "./barrel"\n'
        'export fn id(value: Forwarded<string>): string { value.id }\n'
        'export fn completed(value: Forwarded<string>): boolean { value.completed }\n'
        'export fn missing(value: Forwarded<string>): Array<string> { value.missingUserIds }\n'
        'export fn accepted(value: State): boolean { value == "accepted" }\n'
    )
    uri = (tmp_path / "consumer.tg").as_uri()
    diagnostics = open_doc(lsp, uri, source)
    assert diagnostics.errors == [], diagnostics.errors
    assert "string" in hover_text(lsp.hover(uri, *at(source, "value.id", offset=6)))
    position = at(source, "value.id", offset=6)
    labels = set(completion_labels(lsp.completion(uri, *position)))
    assert {"id", "completed", "missingUserIds"} <= labels, labels


def test_reexported_native_alias_definition_reaches_original_symbol(lsp, tmp_path):
    model = _project(tmp_path)
    source = (
        'import { State as Local } from "./barrel"\n'
        'export fn accepted(value: Local): boolean { value == "accepted" }\n'
    )
    uri = (tmp_path / "navigation.tg").as_uri()
    assert not open_doc(lsp, uri, source).errors
    locations = def_locations(lsp.goto_definition(uri, *at(source, "Local", nth=1)))
    assert locations and locations[0]["uri"] == model.as_uri(), locations
    assert locations[0]["range"]["start"]["line"] == 0, locations


@pytest.mark.parametrize("source,needle", [
    (
        'type Left = { id: string }\ntype Right = { id: number }\n'
        'type Joined = Left & Right\nexport fn pass(value: Joined): Joined { value }\n',
        "contradictory intersection requirements",
    ),
    (
        'type Patch<P> = { path: Option<P | null> }\n'
        'export fn patch<P>(value: P | null): Patch<P> { { path: Some(value) } }\n',
        "cannot distinguish a present value from absence",
    ),
    (
        'type Hidden<T> = Readonly<Option<T>>\n'
        'export fn pass(value: Option<Hidden<number>>): Option<Hidden<number>> { value }\n',
        "cannot distinguish a present value from absence",
    ),
])
def test_native_alias_contract_failures_are_editor_diagnostics(lsp, tmp_path, source, needle):
    uri = (tmp_path / "invalid.tg").as_uri()
    errors = open_doc(lsp, uri, source).errors
    assert any(needle in error["message"] for error in errors), errors


def test_dependency_alias_edit_invalidates_specialization_and_recovers(lsp, tmp_path):
    model = tmp_path / "model.tg"
    original = 'export type Payload = { id: string }\n'
    model.write_text(original)
    assert not open_doc(lsp, model.as_uri(), original).errors
    uri = (tmp_path / "consumer.tg").as_uri()
    source = (
        'import { Payload } from "./model"\n'
        'export fn id(value: Payload): string { value.id }\n'
    )
    assert not open_doc(lsp, uri, source).errors
    for version, replacement, invalid in [
        (2, 'export type Payload = { id: number }\n', True),
        (3, original, False),
    ]:
        lsp.drop_notifications("textDocument/publishDiagnostics")
        lsp.send("textDocument/didChange", {
            "textDocument": {"uri": model.as_uri(), "version": version},
            "contentChanges": [{"text": replacement}],
        }, notification=True)
        publications = lsp.collect_notifications(
            "textDocument/publishDiagnostics", timeout=10, uri=uri,
        )
        assert publications, "alias dependency edit must republish its consumer"
        errors = diag_errors(publications[-1:])
        if invalid:
            assert any("number" in error["message"] and "string" in error["message"] for error in errors), errors
        else:
            assert errors == [], errors
        text = hover_text(lsp.hover(uri, *at(source, "value.id", offset=6)))
        assert ("number" if invalid else "string") in text, text


def test_renamed_type_reexports_navigate_through_multiple_barrels(lsp, tmp_path):
    model = tmp_path / "origin.tg"
    model.write_text('export type State = "accepted" | "rejected"\n')
    (tmp_path / "first.tg").write_text('export { State as Forwarded } from "./origin"\n')
    (tmp_path / "second.tg").write_text('export { Forwarded as PublicState } from "./first"\n')
    source = (
        'import { PublicState as Local } from "./second"\n'
        'export fn accept(value: Local): Local { value }\n'
    )
    uri = (tmp_path / "renamed_navigation.tg").as_uri()
    assert not open_doc(lsp, uri, source).errors
    locations = def_locations(lsp.goto_definition(uri, *at(source, "Local", nth=1)))
    assert locations and locations[0]["uri"] == model.as_uri(), locations
    assert locations[0]["range"]["start"]["line"] == 0, locations


def test_nested_literal_alias_does_not_require_a_separate_consumer_import(lsp, tmp_path):
    (tmp_path / "model.tg").write_text(
        'type State = "open" | "closed"\n'
        'export type Snapshot = { state: State }\n'
    )
    (tmp_path / "barrel.tg").write_text(
        'export { Snapshot as Forwarded } from "./model"\n'
    )
    source = (
        'import { Forwarded } from "./barrel"\n'
        'type State = number\n'
        'export fn open(value: Forwarded): boolean { value.state == "open" }\n'
    )
    uri = (tmp_path / "nested_literal.tg").as_uri()
    diagnostics = open_doc(lsp, uri, source)
    assert diagnostics.errors == [], diagnostics.errors
    text = hover_text(lsp.hover(uri, *at(source, "value.state", offset=6)))
    assert "open" in text and "closed" in text, text
