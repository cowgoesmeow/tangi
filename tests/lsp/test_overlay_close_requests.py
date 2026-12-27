"""Requests following overlay close must use the dependency's disk types."""

from .conftest import hover_text, open_doc


def test_hover_after_dependency_overlay_close(lsp, tmp_path):
    dependency = tmp_path / "dep.fl"
    dependency.write_text('export fn value(): number { 1 }\n')
    main = (tmp_path / "main.fl").as_uri()
    open_doc(lsp, dependency.as_uri(), 'export fn value(): string { "overlay" }\n')
    open_doc(lsp, main, 'import { value } from "./dep"\nconst answer = value()\n')
    assert "string" in hover_text(lsp.hover(main, 0, 10))
    lsp.send("textDocument/didClose", {
        "textDocument": {"uri": dependency.as_uri()}
    }, notification=True)
    assert "number" in hover_text(lsp.hover(main, 0, 10))
