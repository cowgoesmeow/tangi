"""Tests for LSP server initialization and capability advertisement."""

import pytest

from .conftest import open_doc


class TestInitialization:
    """Server responds to initialize with correct capabilities."""

    def test_server_responds(self, lsp):
        assert lsp.init_response is not None and "result" in lsp.init_response

    @pytest.mark.parametrize(
        "capability",
        [
            "hoverProvider",
            "completionProvider",
            "definitionProvider",
            "referencesProvider",
            "documentSymbolProvider",
            "codeActionProvider",
            "documentFormattingProvider",
        ],
    )
    def test_capability_advertised(self, lsp, capability):
        caps = lsp.init_response["result"]["capabilities"]
        assert capability in caps and caps[capability], f"Missing capability: {capability}"

    def test_text_document_sync_full(self, lsp):
        caps = lsp.init_response["result"]["capabilities"]
        sync = caps.get("textDocumentSync")
        assert sync == 1 or (isinstance(sync, dict) and sync.get("change") == 1)

    def test_completion_trigger_characters(self, lsp):
        caps = lsp.init_response["result"]["capabilities"]
        triggers = caps.get("completionProvider", {}).get("triggerCharacters", [])
        assert "." in triggers and "|" in triggers and ">" in triggers

    @pytest.mark.parametrize("newline", ["\n", "\r\n"])
    def test_format_open_buffer(self, lsp, newline):
        uri = "file:///tmp/format.tg"
        source = f'// label{newline}const   x=1 // 𝄞'
        open_doc(lsp, uri, source)
        assert self.format_buffer(lsp, uri) == [{
            "range": {"start": {"line": 0, "character": 0}, "end": {"line": 1, "character": 17}},
            "newText": f'// label{newline}const x = 1 // 𝄞{newline}',
        }]

    @pytest.mark.parametrize("source", ["const x = 1\n", "const x = [", "const x = User { name: name }"])
    def test_no_edit_for_stable_invalid_or_token_changing_buffer(self, lsp, source):
        uri = "file:///tmp/format-no-edit.tg"
        open_doc(lsp, uri, source)
        assert self.format_buffer(lsp, uri) is None

    @staticmethod
    def format_buffer(lsp, uri):
        msg = lsp.send("textDocument/formatting", {
            "textDocument": {"uri": uri}, "options": {"tabSize": 4, "insertSpaces": True},
        })
        return lsp.wait_response(msg)["result"]
