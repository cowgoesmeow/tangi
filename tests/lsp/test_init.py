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

    def test_no_edit_for_stable_buffer(self, lsp):
        uri = "file:///tmp/format-no-edit.tg"
        open_doc(lsp, uri, "const x = 1\n")
        assert self.format_buffer(lsp, uri) is None

    @pytest.mark.parametrize("source", ["const x = [", "const text = `${1 +}`"])
    def test_invalid_formatting_reports_refusal_without_edits(self, lsp, source):
        uri = "file:///tmp/format-invalid.tg"
        open_doc(lsp, uri, source)
        msg = lsp.send("textDocument/formatting", {
            "textDocument": {"uri": uri}, "options": {"tabSize": 4, "insertSpaces": True},
        })
        response = lsp.wait_response(msg)
        assert "result" not in response
        assert "parse error" in response["error"]["message"]
        assert "no formatting edits applied" in response["error"]["message"]

    def test_comment_loss_reports_refusal_without_edits(self, lsp):
        uri = "file:///tmp/format-comment.tg"
        open_doc(lsp, uri, "const x = 1 /* middle */ + 2")
        msg = lsp.send("textDocument/formatting", {
            "textDocument": {"uri": uri}, "options": {"tabSize": 4, "insertSpaces": True},
        })
        response = lsp.wait_response(msg)
        assert "result" not in response
        assert "comment would change" in response["error"]["message"]
        assert "no formatting edits applied" in response["error"]["message"]

    def test_private_field_r1_control_preserves_storage_name(self, lsp):
        uri = "file:///tmp/format-private-storage.tg"
        source = (
            "#[class]\nexport struct Counter { private values: Array<number> = [] }\n"
            "impl Counter { export fn size(self): number { self.values.length } }\n"
        )
        open_doc(lsp, uri, source)
        edits = self.format_buffer(lsp, uri)
        assert len(edits) == 1
        formatted = edits[0]["newText"]
        assert "private values: Array<number> = []" in formatted
        assert "self.values.length" in formatted
        open_doc(lsp, uri, formatted)
        assert self.format_buffer(lsp, uri) is None

    def test_type_test_bindings_survive_formatting_earlier_declarations(self, lsp):
        uri = "file:///tmp/format-type-test.tg"
        source = (
            "fn lead():boolean{true}\n"
            "fn classify(value:unknown):boolean{match value{is string->true,_->false}}\n"
        )
        open_doc(lsp, uri, source)
        edits = self.format_buffer(lsp, uri)
        assert len(edits) == 1
        formatted = edits[0]["newText"]
        assert "is string -> true" in formatted
        open_doc(lsp, uri, formatted)
        assert self.format_buffer(lsp, uri) is None

    def test_overload_signatures_keep_terminators_and_comments(self, lsp):
        uri = "file:///tmp/format-overloads.tg"
        source = (
            '/// count contract\nexport fn choose(kind:"count"):number; // count\n'
            '/// label contract\nexport fn choose(kind:"label"):string;\n'
            'export fn choose(kind){match kind{"count"->1,_->"label"}}\n'
        )
        open_doc(lsp, uri, source)
        edits = self.format_buffer(lsp, uri)
        assert len(edits) == 1
        formatted = edits[0]["newText"]
        assert 'export fn choose(kind: "count"): number; // count' in formatted
        assert 'export fn choose(kind: "label"): string;' in formatted
        assert "/// count contract" in formatted and "/// label contract" in formatted
        open_doc(lsp, uri, formatted)
        assert self.format_buffer(lsp, uri) is None

    @staticmethod
    def format_buffer(lsp, uri):
        msg = lsp.send("textDocument/formatting", {
            "textDocument": {"uri": uri}, "options": {"tabSize": 4, "insertSpaces": True},
        })
        return lsp.wait_response(msg)["result"]
