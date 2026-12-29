"""Flow scopes and lifted mapper effects in a live editor."""

from .conftest import URI, at, completion_labels, hover_text, open_doc


def test_flow_binds_promised_success_and_reports_bad_steps(lsp):
    source = """async fn scale(value: number): number { value * 2 }
export fn run(input: Result<number, string>) {
    flow {
        const doubled = input.map(scale)?
        doubled + 1
    }
}
"""
    assert not open_doc(lsp, URI, source).errors
    assert "number" in hover_text(lsp.hover(URI, *at(source, "doubled")))
    broken = source.replace("input.map(scale)?", "scale(1)?")
    assert any("cannot bind" in d["message"] for d in open_doc(lsp, URI, broken).errors)


def test_flow_local_bindings_are_offered_inside_their_scope(lsp):
    source = """export fn run(input: Result<number, string>) {
    flow {
        const doubled = input?
        doubled + 1
    }
}
"""
    assert not open_doc(lsp, URI, source).errors
    line, character = at(source, "doubled +")
    labels = completion_labels(lsp.completion(URI, line, character + 3))
    assert "doubled" in labels, labels
