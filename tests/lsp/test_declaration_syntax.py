"""Editor behavior for structural types, nominal declarations and inherent impls."""

import pytest

from .conftest import at, completion_labels, def_locations, hover_text, open_doc


DECLARATIONS = """\
type Fields = { count: number }
struct Counter { count: number }
enum Event<T> { Idle, Changed(T), Named { value: T }, }
impl Counter {
    fn increment(self): number { self.count + 1 }
}
const counter = Counter { count: 1 }
"""


@pytest.mark.parametrize("expression", ["counter.inc", "counter |> inc"])
def test_inherent_method_completion_dot_and_pipe(lsp, tmp_path, expression):
    uri = (tmp_path / "methods.fl").as_uri()
    source = DECLARATIONS + f"const result = {expression}\n"
    open_doc(lsp, uri, source)
    line, col = at(source, expression, offset=len(expression))
    assert "increment" in completion_labels(lsp.completion(uri, line, col))


@pytest.mark.parametrize("imports,visible", [("Counter", True), ("other", False)])
def test_dot_completion_respects_import_scope(lsp, tmp_path, imports, visible):
    producer = tmp_path / "producer.fl"
    producer.write_text(
        'export struct Counter { count: number }\n'
        'export impl Counter { fn increment(self): number { self.count + 1 } }\n'
        'export const other = 1\n'
    )
    uri = (tmp_path / "consumer.fl").as_uri()
    local = "" if visible else "struct Counter { count: number }\n"
    source = (f'import {{ {imports} }} from "./producer"\n{local}'
              'const counter = Counter { count: 1 }\nconst result = counter.inc')
    open_doc(lsp, uri, source)
    line, col = at(source, "counter.inc", offset=len("counter.inc"))
    labels = completion_labels(lsp.completion(uri, line, col))
    assert ("increment" in labels) == visible, labels


def test_primitive_extensions_are_pipe_only(lsp, tmp_path):
    uri = (tmp_path / "primitive.fl").as_uri()
    source = 'impl string { fn excited(self): string { self } }\nconst text = "hi"\nconst a = text.exc'
    open_doc(lsp, uri, source)
    line, col = at(source, "text.exc", offset=len("text.exc"))
    assert "excited" not in completion_labels(lsp.completion(uri, line, col))


@pytest.mark.parametrize("expression", ["counter.increment()", "counter |> increment"])
def test_inherent_method_hover_and_definition(lsp, tmp_path, expression):
    uri = (tmp_path / "method_reference.fl").as_uri()
    source = DECLARATIONS + f"const result = {expression}\n"
    result = open_doc(lsp, uri, source)
    assert result.errors == [], result.errors
    line, col = at(source, expression, offset=expression.index("increment") + 1)
    detail = hover_text(lsp.hover(uri, line, col))
    assert detail is not None and "number" in detail, detail
    locations = def_locations(lsp.goto_definition(uri, line, col))
    assert any(location["uri"] == uri and location["range"]["start"]["line"] == 4
               for location in locations), locations


@pytest.mark.parametrize("name,signature", [
    ("Fields", "type Fields ="),
    ("Counter", "struct Counter {"),
    ("Event", "enum Event<T> {"),
])
def test_exported_declaration_hover_and_definition(lsp, tmp_path, name, signature):
    producer = tmp_path / "types.fl"
    declarations = (
        "export type Fields = { count: number }\n"
        "export struct Counter { count: number }\n"
        "export enum Event<T> { Idle, Changed(T), Named { value: T }, }\n"
    )
    producer.write_text(declarations)
    result = open_doc(lsp, producer.as_uri(), declarations)
    assert result.errors == [], result.errors
    line, col = at(declarations, name, offset=1)
    detail = hover_text(lsp.hover(producer.as_uri(), line, col))
    assert detail is not None and signature in detail, detail
    if name == "Event":
        assert "Named { value: T }" in detail, detail
    uri = (tmp_path / "consumer.fl").as_uri()
    argument = "Event<number>" if name == "Event" else name
    source = f'import {{ {name} }} from "./types"\nfn inspect(value: {argument}): number {{ 1 }}\n'
    result = open_doc(lsp, uri, source)
    assert result.errors == [], result.errors
    line, col = at(source, f"value: {name}", offset=len("value: ") + 1)
    locations = def_locations(lsp.goto_definition(uri, line, col))
    assert any(location["uri"] == producer.as_uri() for location in locations), locations


@pytest.mark.parametrize("prefix,keyword,snippet", [
    ("ty", "type", "type ${1:Name} = ${0:Type}"),
    ("str", "struct", "struct ${1:Name} {"),
    ("enu", "enum", "enum ${1:Name} {"),
    ("imp", "impl", "impl ${1:Type} {"),
])
def test_declaration_keyword_snippets(lsp, tmp_path, prefix, keyword, snippet):
    uri = (tmp_path / "keyword.fl").as_uri()
    open_doc(lsp, uri, prefix)
    response = lsp.completion(uri, 0, len(prefix))["result"]
    suggestions = response if isinstance(response, list) else response.get("items", [])
    suggestion = next(item for item in suggestions if item["label"] == keyword)
    assert suggestion["insertText"].startswith(snippet), suggestion
    assert "typealias" not in {item["label"] for item in suggestions}
