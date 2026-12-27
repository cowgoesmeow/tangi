"""Cross-file pipe discovery uses the exported binding, not its spelling."""

from .conftest import completion_labels, open_doc


def test_pipe_candidates_exclude_private_nested_and_shadowed_functions(lsp, tmp_path):
    exported = (tmp_path / "exported.fl").as_uri()
    main = (tmp_path / "main.fl").as_uri()
    open_doc(lsp, exported, '''export fn pipeVisible(value: number): number { value }
fn pipePrivate(value: number): number { value }
fn outer(value: number): number {
    fn pipeVisible(value: string): string { value }
    fn pipeNested(value: number): number { value }
    value
}
''')
    line = "const answer = 1 |> pipe"
    open_doc(lsp, main, line + "\n")
    response = lsp.completion(main, 0, len(line))
    labels = completion_labels(response)
    assert "pipeVisible" in labels, labels
    assert "pipePrivate" not in labels, labels
    assert "pipeNested" not in labels, labels
    result = response["result"]
    items = result if isinstance(result, list) else result["items"]
    visible = [item for item in items if item["label"] == "pipeVisible"]
    assert len(visible) == 1, visible
    assert "number" in visible[0]["detail"], visible
    assert "import { pipeVisible }" in visible[0]["additionalTextEdits"][0]["newText"]
