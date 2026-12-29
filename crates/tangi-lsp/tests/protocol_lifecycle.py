"""Run: python3 protocol_lifecycle.py /absolute/path/to/tangi"""
import json
import pathlib
import queue
import subprocess
import sys
import tempfile
import threading
import unittest

BINARY = sys.argv.pop(1)


class ProtocolLifecycle(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory()
        self.root = pathlib.Path(self.directory.name)
        (self.root / "package.json").write_text('{"type":"module"}')
        self.start_server()

    def start_server(self):
        self.process = subprocess.Popen([BINARY, "lsp"], stdin=subprocess.PIPE,
                                        stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
        self.messages = queue.Queue()
        self.sequence = 0
        self.saved = []
        self.reader = threading.Thread(target=self.read_messages, daemon=True)
        self.reader.start()
        self.request("initialize", {"rootUri": self.root.as_uri(), "capabilities": {}})
        self.send("initialized", {})

    def read_messages(self):
        try:
            while True:
                headers = {}
                while True:
                    line = self.process.stdout.readline()
                    if not line:
                        return
                    if line == b"\r\n":
                        break
                    key, value = line.decode().split(":", 1)
                    headers[key.lower()] = value.strip()
                self.messages.put(json.loads(self.process.stdout.read(int(headers["content-length"]))))
        except Exception as error:
            self.messages.put(error)

    def send(self, method, params, identifier=None):
        message = {"jsonrpc": "2.0", "method": method}
        if params is not None:
            message["params"] = params
        if identifier is not None:
            message["id"] = identifier
        data = json.dumps(message).encode()
        self.process.stdin.write(f"Content-Length: {len(data)}\r\n\r\n".encode() + data)
        self.process.stdin.flush()

    def receive(self, predicate):
        for index, message in enumerate(self.saved):
            if predicate(message):
                return self.saved.pop(index)
        import time
        deadline = time.monotonic() + 10
        while True:
            message = self.messages.get(timeout=max(0.001, deadline - time.monotonic()))
            if isinstance(message, Exception):
                raise message
            if predicate(message):
                return message
            self.saved.append(message)

    def request(self, method, params):
        self.sequence += 1
        self.send(method, params, self.sequence)
        response = self.receive(lambda message: message.get("id") == self.sequence)
        self.assertNotIn("error", response, response)
        return response.get("result")

    def open(self, name, source):
        path = self.root / name
        path.write_text(source)
        uri = path.as_uri()
        self.send("textDocument/didOpen", {"textDocument": {
            "uri": uri, "languageId": "tangi", "version": 1, "text": source}})
        self.diagnostics(uri, 1)
        return uri

    def diagnostics(self, uri, version):
        return self.receive(lambda message: message.get("method") == "textDocument/publishDiagnostics"
                            and message["params"]["uri"] == uri
                            and message["params"].get("version") == version)["params"]["diagnostics"]

    def change(self, uri, version, source):
        self.send("textDocument/didChange", {"textDocument": {"uri": uri, "version": version},
                                            "contentChanges": [{"text": source}]})

    def complete(self, uri, line, character):
        result = self.request("textDocument/completion", {"textDocument": {"uri": uri},
                                                         "position": {"line": line, "character": character}})
        return result if isinstance(result, list) else (result or {}).get("items", [])

    def test_burst_current_diagnostics_and_dependency_close(self):
        dependency = self.open("dep.tg", "export fn value(): number { 1 }\n")
        consumer = self.open("main.tg", 'import { value } from "./dep"\nexport const answer: number = value()\n')
        for version in range(2, 20):
            self.change(dependency, version, 'export fn value(): string { "unsaved" }\n')
        self.diagnostics(dependency, 19)
        self.assertTrue(any(d["severity"] == 1 for d in self.diagnostics(consumer, 1)))
        self.send("textDocument/didClose", {"textDocument": {"uri": dependency}})
        self.receive(lambda message: message.get("method") == "textDocument/publishDiagnostics"
                     and message["params"]["uri"] == consumer
                     and message["params"]["diagnostics"] == [])
        hover = self.request("textDocument/hover", {"textDocument": {"uri": consumer},
                                                   "position": {"line": 1, "character": 31}})
        self.assertIn("number", json.dumps(hover))

    def test_unimported_unsaved_provider_then_disk_on_close(self):
        provider = self.open("provider.tg", "export fn oldName(): number { 1 }\n")
        consumer = self.open("main.tg", "const answer = 1\nnewN\n")
        self.change(provider, 2, "export fn newName(): number { 2 }\n")
        labels = [item["label"] for item in self.complete(consumer, 1, 4)]
        self.assertTrue(any("newName" in label for label in labels), labels)
        self.send("textDocument/didClose", {"textDocument": {"uri": provider}})
        self.change(consumer, 2, "const answer = 1\noldN\n")
        labels = [item["label"] for item in self.complete(consumer, 1, 4)]
        self.assertTrue(any("oldName" in label for label in labels), labels)
        self.assertFalse(any("newName" in label for label in labels), labels)

    def test_closed_importer_disk_edit_and_restart(self):
        definition = self.open("definition.tg", "export fn identity(x: number): number { x }\n")
        importer = self.root / "consumer.tg"
        importer.write_text('import { identity } from "./definition"\nconst one = identity(1)\n')
        params = {"textDocument": {"uri": definition}, "position": {"line": 0, "character": 12},
                  "context": {"includeDeclaration": False}}
        first = self.request("textDocument/references", params)
        self.assertTrue(any(site["uri"] == importer.as_uri() for site in first))
        importer.write_text('import { identity } from "./definition"\n\n\nconst two = identity(2)\n')
        second = self.request("textDocument/references", params)
        self.assertTrue(any(site["uri"] == importer.as_uri() and site["range"]["start"]["line"] == 3
                            for site in second), second)
        renamed = self.root / "renamed.tg"
        importer.rename(renamed)
        sites = self.request("textDocument/references", params)
        self.assertTrue(any(site["uri"] == renamed.as_uri() for site in sites), sites)
        self.assertFalse(any(site["uri"] == importer.as_uri() for site in sites), sites)
        importer = renamed
        importer.unlink()
        self.assertFalse(any(site["uri"] == importer.as_uri()
                             for site in (self.request("textDocument/references", params) or [])))
        self.stop_server()
        self.start_server()
        self.open("definition.tg", "export fn identity(x: number): number { x }\n")
        self.assertFalse(any(site["uri"] == importer.as_uri()
                             for site in (self.request("textDocument/references", params) or [])))

    def test_nested_root_completion_does_not_leak_parent_provider(self):
        self.open("provider.tg", "export fn parentOnly(): number { 1 }\n")
        nested = self.root / "nested"
        nested.mkdir()
        (nested / "package.json").write_text('{"type":"module"}')
        consumer = self.open("nested/main.tg", "parentO\n")
        labels = [item["label"] for item in self.complete(consumer, 0, 7)]
        self.assertFalse(any("parentOnly" in label for label in labels), labels)

    def stop_server(self):
        try:
            self.request("shutdown", None)
            self.send("exit", None)
            self.process.wait(timeout=5)
        finally:
            if self.process.poll() is None:
                self.process.kill()
                self.process.wait()
            self.process.stdin.close()
            self.process.stdout.close()
            self.reader.join(timeout=1)

    def tearDown(self):
        try:
            self.stop_server()
        finally:
            self.directory.cleanup()


if __name__ == "__main__":
    unittest.main()
