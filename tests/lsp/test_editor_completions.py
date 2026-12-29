"""Contextual suggestions and linked dependency auto-import edits."""

import json

from .conftest import completion_labels, open_doc


def items(response):
    result = response["result"]
    return result if isinstance(result, list) else result.get("items", [])


def linked_package(tmp_path, source, extension="tg"):
    package = tmp_path / "packages" / "widgets"
    package.mkdir(parents=True)
    (package / "package.json").write_text(json.dumps({
        "name": "@demo/widgets",
        "exports": {".": {"tangi": f"./index.{extension}"}, "./extra": {"source": "./extra.tg"}, "./private": None},
    }))
    (package / f"index.{extension}").write_text(source)
    (package / "extra.tg").write_text('export fn extraWidget(): number { 2 }\n')
    (package / "private.tg").write_text('export fn hiddenWidget(): number { 3 }\n')
    app = tmp_path / "app"
    app.mkdir()
    (app / "package.json").write_text(json.dumps({"dependencies": {"@demo/widgets": "workspace:*"}}))
    scope = app / "node_modules" / "@demo"
    scope.mkdir(parents=True)
    (scope / "widgets").symlink_to(package, target_is_directory=True)
    return app


def test_unopened_linked_exports_use_bare_import_and_hide_private(lsp, tmp_path):
    app = linked_package(tmp_path, 'export fn publicWidget(): number { 1 }\nfn privateWidget(): number { 0 }\n')
    uri = (app / "main.tg").as_uri()
    open_doc(lsp, uri, "\n")
    suggestions = items(lsp.completion(uri, 0, 0))
    public = [item for item in suggestions if item["label"] == "publicWidget"]
    assert len(public) == 1
    assert public[0]["additionalTextEdits"][0]["newText"] == 'import { publicWidget } from "@demo/widgets"\n'
    extra = next(item for item in suggestions if item["label"] == "extraWidget")
    assert 'from "@demo/widgets/extra"' in extra["additionalTextEdits"][0]["newText"]
    assert not {"privateWidget", "hiddenWidget"} & {item["label"] for item in suggestions}


def test_linked_completion_tracks_unsaved_public_names(lsp, tmp_path):
    app = linked_package(tmp_path, 'export const oldWidget = 1\n')
    uri = (app / 'main.tg').as_uri()
    open_doc(lsp, uri, '\n')
    open_doc(lsp, (tmp_path / 'packages/widgets/index.tg').as_uri(), 'export const newWidget = 2\n')
    labels = completion_labels(lsp.completion(uri, 0, 0))
    assert 'newWidget' in labels and 'oldWidget' not in labels


def test_existing_import_is_not_duplicated(lsp, tmp_path):
    app = linked_package(tmp_path, 'export fn publicWidget(): number { 1 }\n')
    uri = (app / "main.tg").as_uri()
    open_doc(lsp, uri, 'import { publicWidget } from "@demo/widgets"\n\n')
    matches = [item for item in items(lsp.completion(uri, 1, 0)) if item["label"] == "publicWidget"]
    assert len(matches) == 1
    assert not matches[0].get("additionalTextEdits")


def test_typed_component_attributes_are_not_dom_attributes(lsp, tmp_path):
    uri = (tmp_path / "component.tg").as_uri()
    source = 'struct Props { caption: string, count: number }\nfn Card(props: Props): number { 1 }\nconst view = <Card ca\n'
    open_doc(lsp, uri, source)
    result = items(lsp.completion(uri, 2, len("const view = <Card ca")))
    assert [item["label"] for item in result] == ["caption"]
    assert "string" in result[0]["detail"]


def test_member_context_filters_fields_and_globals(lsp, tmp_path):
    uri = (tmp_path / "member.tg").as_uri()
    source = 'struct Profile { caption: string, count: number }\nconst profile = Profile { caption: "x", count: 1 }\nconst globalCaption = 1\nconst result = profile.ca\n'
    open_doc(lsp, uri, source)
    labels = completion_labels(lsp.completion(uri, 3, len("const result = profile.ca")))
    assert "caption" in labels
    assert "count" not in labels
    assert "globalCaption" not in labels


def test_linked_typescript_public_exports(lsp, tmp_path):
    app = linked_package(tmp_path, 'export * from "./public";\n', "ts")
    target = tmp_path / "packages/widgets/public.ts"
    target.write_text('export function typedWidget(value: number): number { return value; }\nfunction secretWidget() { return 0; }\n')
    uri = (app / "main.tg").as_uri()
    open_doc(lsp, uri, "\n")
    suggestions = items(lsp.completion(uri, 0, 0))
    exported = next(item for item in suggestions if item["label"] == "typedWidget")
    assert 'from "@demo/widgets"' in exported["additionalTextEdits"][0]["newText"]
    assert "secretWidget" not in {item["label"] for item in suggestions}
    target.write_text('export const updatedWidget = 1;\n')
    labels = completion_labels(lsp.completion(uri, 0, 0))
    assert 'updatedWidget' in labels and 'typedWidget' not in labels


def test_component_attribute_already_present_is_not_suggested(lsp, tmp_path):
    uri = (tmp_path / "existing_prop.tg").as_uri()
    source = 'struct Props { caption: string, count: number }\nfn Card(props: Props): number { 1 }\nconst view = <Card caption={"x"} c\n'
    open_doc(lsp, uri, source)
    labels = completion_labels(lsp.completion(uri, 2, len('const view = <Card caption={"x"} c')))
    assert "count" in labels
    assert "caption" not in labels


def test_incomplete_let_keyword(lsp, tmp_path):
    uri = (tmp_path / "keyword.tg").as_uri()
    open_doc(lsp, uri, "le")
    suggestions = items(lsp.completion(uri, 0, 2))
    assert next(item for item in suggestions if item["label"] == "let")["insertText"].startswith("let ")


def test_import_quote_offers_local_and_declared_dependencies(lsp, tmp_path):
    (tmp_path / "helper.tg").write_text("export const helper = 1\n")
    (tmp_path / "tangi.config.tg").write_text("const config = 1\n")
    (tmp_path / "package.json").write_text(json.dumps({"dependencies": {"demo-library": "*", "@demo/ui": "*"}}))
    uri = (tmp_path / "main.tg").as_uri()
    source = 'import { helper } from "'
    open_doc(lsp, uri, source)
    labels = completion_labels(lsp.completion(uri, 0, len(source)))
    assert {"helper", "demo-library", "@demo/ui"} <= set(labels)
    assert "tangi.config" not in labels


def test_dependency_prefix_replaces_scoped_specifier(lsp, tmp_path):
    (tmp_path / "package.json").write_text(json.dumps({"dependencies": {"@demo/ui": "*"}}))
    uri = (tmp_path / "main.tg").as_uri()
    source = 'import { Widget } from "@demo/u'
    open_doc(lsp, uri, source)
    suggestion = next(item for item in items(lsp.completion(uri, 0, len(source))) if item["label"] == "@demo/ui")
    assert suggestion["textEdit"]["newText"] == "@demo/ui"
    assert suggestion["textEdit"]["range"]["start"]["character"] == source.index('"') + 1


def test_jsx_space_offers_attributes(lsp, tmp_path):
    uri = (tmp_path / "jsx.tg").as_uri()
    source = "const view = <button "
    open_doc(lsp, uri, source)
    assert "className" in completion_labels(lsp.completion(uri, 0, len(source)))


def test_comparison_does_not_enter_jsx_context(lsp, tmp_path):
    uri = (tmp_path / "compare.tg").as_uri()
    source = "const limit = 10\nconst result = 1 < li"
    open_doc(lsp, uri, source)
    labels = completion_labels(lsp.completion(uri, 1, len("const result = 1 < li")))
    assert "limit" in labels
    assert "className" not in labels


def test_pipe_modules_take_precedence_over_ambient_globals(lsp, tmp_path):
    (tmp_path / "tsconfig.json").write_text('{"compilerOptions":{"lib":["ES2022","DOM"]}}')
    for suffix, expected in [("Arr", "Array"), ("Array.", "map"), ("Array.red", "reduce"), ("Option.", "unwrapOr")]:
        uri = (tmp_path / f"{expected}.tg").as_uri()
        line = f"    const result = items |> {suffix}"
        open_doc(lsp, uri, f"fn quote(items: Array<number>) {{\n{line}\n    items\n}}\n")
        labels = completion_labels(lsp.completion(uri, 1, len(line)))
        assert expected in labels
        assert "toString" not in labels


def test_bound_module_name_keeps_its_own_fields(lsp, tmp_path):
    uri = (tmp_path / "bound.tg").as_uri()
    line = "    Array.ca"
    open_doc(lsp, uri, f"struct Profile {{ caption: string }}\nfn read(Array: Profile) {{\n{line}\n}}\n")
    assert completion_labels(lsp.completion(uri, 2, len(line))) == ["caption"]


def test_unknown_module_member_prefix_does_not_leak_keywords(lsp, tmp_path):
    uri = (tmp_path / "module.tg").as_uri()
    source = "const result = Array.zzz"
    open_doc(lsp, uri, source)
    assert completion_labels(lsp.completion(uri, 0, len(source))) == []


def test_module_name_and_side_effect_import(lsp, tmp_path):
    (tmp_path / "helper.tg").write_text("export const value = 42\n")
    uri = (tmp_path / "main.tg").as_uri()
    source = 'import "./he"\nconst values = Arr'
    open_doc(lsp, uri, source)
    result = items(lsp.completion(uri, 0, len('import "./he')))
    helper = next(item for item in result if item["label"] == "helper")
    assert helper["textEdit"]["newText"] == "./helper"
    assert "Array" in completion_labels(lsp.completion(uri, 1, len("const values = Arr")))


def test_imported_member_prefix_keeps_unused_siblings(lsp, tmp_path):
    (tmp_path / "foreign.ts").write_text(
        "export declare const sdk: { foo: number; foobar: string; "
        "rest: [string, ...number[]] };\n"
    )
    uri = (tmp_path / "main.tg").as_uri()
    source = 'import trusted { sdk } from "./foreign"\nexport const value = sdk.foo\n'
    assert not open_doc(lsp, uri, source).errors
    labels = completion_labels(lsp.completion(uri, 1, len("export const value = sdk.fo")))
    assert sorted(labels) == ["foo", "foobar"]
