"""Opt-in candidate audit against a disposable copy of a real workspace."""
import os
from pathlib import Path
import shutil
import subprocess

import pytest

from .conftest import LspClient, completion_labels, def_locations, diag_errors, hover_text


def position(source, needle):
    offset = source.index(needle)
    before = source[:offset]
    return before.count("\n"), len(before.rsplit("\n", 1)[-1])


def test_disposable_real_multi_package_workspace(request, tmp_path):
    configured = os.environ.get("TANGI_REAL_WORKSPACE")
    if not configured:
        pytest.skip("set TANGI_REAL_WORKSPACE to audit a disposable real consumer")
    original = Path(configured).resolve()
    root = tmp_path / "consumer"
    root.mkdir()
    for name in ("package.json", "tsconfig.json", "bun.lock"):
        shutil.copy2(original / name, root / name)
    skip = shutil.ignore_patterns(".*", "node_modules", "dist", "coverage", "*.pem", "*.key")
    for name in ("apps", "packages"):
        shutil.copytree(original / name, root / name, ignore=skip)
    # Resolve package links inside the copy; never import the user's outputs.
    subprocess.run(["bun", "install", "--frozen-lockfile", "--ignore-scripts"], cwd=root, check=True)
    binary = Path(request.config.getoption("--tangi-bin")).resolve()
    env = {**os.environ, "PATH": str(binary.parent) + os.pathsep + os.environ["PATH"]}
    subprocess.run(["bun", "run", "build"], cwd=root, check=True, env=env)
    client = LspClient(str(Path(request.config.getoption("--tangi-bin")).resolve()))
    try:
        client.initialize()
        entry = root / "apps/tangi/src/index.tg"
        source = entry.read_text()
        uri = entry.as_uri()
        client.open_doc(uri, source)
        published = client.collect_notifications("textDocument/publishDiagnostics", timeout=15, uri=uri)
        assert published, "candidate never published consumer diagnostics"
        line, column = position(source, "quote(items, code)")
        hover = hover_text(client.hover(uri, line, column))
        assert hover and "quote" in hover, hover
        definitions = def_locations(client.goto_definition(uri, line, column))
        assert any(location["uri"].endswith("/packages/checkout/src/index.tg") for location in definitions), definitions
        line, column = position(source, "q.subtotal")
        labels = completion_labels(client.completion(uri, line, column + 2))
        assert {"bags", "subtotal", "discount", "shipping", "total"} <= set(labels), labels
        references = client.references(uri, *position(source, "summary(result)"))
        assert references and len(references.get("result", [])) >= 2, references
        assert not diag_errors(published), "\n".join(error["message"] for error in diag_errors(published))
    finally:
        client.shutdown()
