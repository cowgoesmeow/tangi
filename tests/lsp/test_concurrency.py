"""Discover explicit bounded concurrency without changing sequential await."""

import pytest

from .conftest import URI, completion_labels, open_doc


@pytest.mark.parametrize("prefix,label", [
    ("Promise.mapCon", "mapConcurrent"),
    ("Promise.mapConcurrentWith", "mapConcurrentWithSignal"),
    ("Promise.time", "timeout"),
    ("Promise.ret", "retry"),
    ("Promise.retryWith", "retryWithSignal"),
    ("Promise.delayWith", "delayWithSignal"),
    ("AbortSignal.ab", "aborted"),
    ("AbortSignal.throw", "throwIfAborted"),
    ("[1, 2] |> Promise.mapCon", "mapConcurrent"),
])
def test_concurrency_completion(lsp, prefix, label):
    line = f"const work = {prefix}"
    open_doc(lsp, URI, line + "\n")
    labels = completion_labels(lsp.completion(URI, 0, len(line)))
    assert label in labels, labels
