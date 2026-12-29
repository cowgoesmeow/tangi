"""Postfix await, propagated errors, and ordinary identifier scopes."""

from .conftest import URI, at, completion_labels, def_locations, hover_text, open_doc


def test_postfix_await_inferred_return_and_propagated_error(lsp):
    source = """async fn loadOrder(input: Result<number, string>): Result<number, string> { input }
export fn run(input: Result<number, string>) {
    const doubled = loadOrder(input).await?
    Ok(doubled + 1)
}
const result = run(Ok(2))
"""
    assert not open_doc(lsp, URI, source).errors
    signature = hover_text(lsp.hover(URI, *at(source, "run(input")))
    assert "Promise" in signature, signature
    assert "Result" in signature and "number" in signature and "string" in signature, signature
    result = hover_text(lsp.hover(URI, *at(source, "result =")))
    assert "Promise" in result and "Result" in result and "string" in result, result
    assert "number" in hover_text(lsp.hover(URI, *at(source, "doubled =")))
    line, character = at(source, "doubled +")
    labels = completion_labels(lsp.completion(URI, line, character + 3))
    assert "doubled" in labels, labels
    locs = def_locations(lsp.goto_definition(URI, line, character + 2))
    assert any(loc["range"]["start"]["line"] == 2 for loc in locs), locs
    broken = source.replace("loadOrder(input).await?", "loadOrder(input)?")
    assert open_doc(lsp, URI, broken).errors


def test_flow_is_an_ordinary_binding_and_completion(lsp):
    source = """fn flow(value: number): number { value + 1 }
export fn run(input: Result<number, string>) {
    const doubled = input?
    Ok(flow(doubled))
}
"""
    assert not open_doc(lsp, URI, source).errors
    line, character = at(source, "flow(doubled)")
    labels = completion_labels(lsp.completion(URI, line, character + 2))
    assert "flow" in labels, labels
    locs = def_locations(lsp.goto_definition(URI, line, character + 1))
    assert any(loc["range"]["start"]["line"] == 0 for loc in locs), locs
    assert "number" in hover_text(lsp.hover(URI, line, character + 7))
