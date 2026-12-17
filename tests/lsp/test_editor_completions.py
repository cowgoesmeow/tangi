"""Contextual suggestions and linked dependency auto-import edits."""

import json

from .conftest import completion_labels, open_doc


def items(response):
    result = response["result"]
    return result if isinstance(result, list) else result.get("items", [])


def linked_package(tmp_path, source, extension="fl"):
    package = tmp_path / "packages" / "widgets"
    package.mkdir(parents=True)
    (package / "package.json").write_text(json.dumps({
        "name": "@demo/widgets",
        "exports": {".": {"floe": f"./index.{extension}"}, "./extra": {"source": "./extra.fl"}, "./private": None},
    }))
    (package / f"index.{extension}").write_text(source)
    (package / "extra.fl").write_text('export let extraWidget() -> number = { 2 }\n')
    (package / "private.fl").write_text('export let hiddenWidget() -> number = { 3 }\n')
    app = tmp_path / "app"
    app.mkdir()
    (app / "package.json").write_text(json.dumps({"dependencies": {"@demo/widgets": "workspace:*"}}))
    scope = app / "node_modules" / "@demo"
    scope.mkdir(parents=True)
    (scope / "widgets").symlink_to(package, target_is_directory=True)
    return app


def test_unopened_linked_exports_use_bare_import_and_hide_private(lsp, tmp_path):
    app = linked_package(tmp_path, 'export let publicWidget() -> number = { 1 }\nlet privateWidget() -> number = { 0 }\n')
    uri = (app / "main.fl").as_uri()
    open_doc(lsp, uri, "\n")
    suggestions = items(lsp.completion(uri, 0, 0))
    public = [item for item in suggestions if item["label"] == "publicWidget"]
    assert len(public) == 1
    assert public[0]["additionalTextEdits"][0]["newText"] == 'import { publicWidget } from "@demo/widgets"\n'
    extra = next(item for item in suggestions if item["label"] == "extraWidget")
    assert 'from "@demo/widgets/extra"' in extra["additionalTextEdits"][0]["newText"]
    assert not {"privateWidget", "hiddenWidget"} & {item["label"] for item in suggestions}


def test_linked_completion_tracks_unsaved_public_names(lsp, tmp_path):
    app = linked_package(tmp_path, 'export let oldWidget = 1\n')
    uri = (app / 'main.fl').as_uri()
    open_doc(lsp, uri, '\n')
    open_doc(lsp, (tmp_path / 'packages/widgets/index.fl').as_uri(), 'export let newWidget = 2\n')
    labels = completion_labels(lsp.completion(uri, 0, 0))
    assert 'newWidget' in labels and 'oldWidget' not in labels


def test_existing_import_is_not_duplicated(lsp, tmp_path):
    app = linked_package(tmp_path, 'export let publicWidget() -> number = { 1 }\n')
    uri = (app / "main.fl").as_uri()
    open_doc(lsp, uri, 'import { publicWidget } from "@demo/widgets"\n\n')
    matches = [item for item in items(lsp.completion(uri, 1, 0)) if item["label"] == "publicWidget"]
    assert len(matches) == 1
    assert not matches[0].get("additionalTextEdits")


def test_typed_component_attributes_are_not_dom_attributes(lsp, tmp_path):
    uri = (tmp_path / "component.fl").as_uri()
    source = 'type Props = { caption: string, count: number }\nlet Card(props: Props) -> number = { 1 }\nlet view = <Card ca\n'
    open_doc(lsp, uri, source)
    result = items(lsp.completion(uri, 2, len("let view = <Card ca")))
    assert [item["label"] for item in result] == ["caption"]
    assert "string" in result[0]["detail"]


def test_member_context_filters_fields_and_globals(lsp, tmp_path):
    uri = (tmp_path / "member.fl").as_uri()
    source = 'type Profile = { caption: string, count: number }\nlet profile = Profile { caption: "x", count: 1 }\nlet globalCaption = 1\nlet result = profile.ca\n'
    open_doc(lsp, uri, source)
    labels = completion_labels(lsp.completion(uri, 3, len("let result = profile.ca")))
    assert "caption" in labels
    assert "count" not in labels
    assert "globalCaption" not in labels


def test_linked_typescript_public_exports(lsp, tmp_path):
    app = linked_package(tmp_path, 'export * from "./public";\n', "ts")
    target = tmp_path / "packages/widgets/public.ts"
    target.write_text('export function typedWidget(value: number): number { return value; }\nfunction secretWidget() { return 0; }\n')
    uri = (app / "main.fl").as_uri()
    open_doc(lsp, uri, "\n")
    suggestions = items(lsp.completion(uri, 0, 0))
    exported = next(item for item in suggestions if item["label"] == "typedWidget")
    assert 'from "@demo/widgets"' in exported["additionalTextEdits"][0]["newText"]
    assert "secretWidget" not in {item["label"] for item in suggestions}
    target.write_text('export const updatedWidget = 1;\n')
    labels = completion_labels(lsp.completion(uri, 0, 0))
    assert 'updatedWidget' in labels and 'typedWidget' not in labels


def test_component_attribute_already_present_is_not_suggested(lsp, tmp_path):
    uri = (tmp_path / "existing_prop.fl").as_uri()
    source = 'type Props = { caption: string, count: number }\nlet Card(props: Props) -> number = { 1 }\nlet view = <Card caption={"x"} c\n'
    open_doc(lsp, uri, source)
    labels = completion_labels(lsp.completion(uri, 2, len('let view = <Card caption={"x"} c')))
    assert "count" in labels
    assert "caption" not in labels
