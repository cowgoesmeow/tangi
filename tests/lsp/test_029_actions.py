"""Checked editor actions against current, unsaved document snapshots."""

import pytest

from .conftest import URI, LspClient, open_doc, result_list
from .test_code_actions import ACTION_CAPABILITIES, actions_for, apply_action


@pytest.fixture(scope="module")
def lsp(request):
    client = LspClient(request.config.getoption("--tangi-bin"))
    client.initialize(ACTION_CAPABILITIES)
    yield client
    client.shutdown()


def annotations(lsp, uri, line=0, only=None):
    context = {"diagnostics": []}
    if only is not None:
        context["only"] = only
    request = lsp.send("textDocument/codeAction", {
        "textDocument": {"uri": uri},
        "range": {"start": {"line": line, "character": 0},
                  "end": {"line": line, "character": 0}},
        "context": context,
    })
    return result_list(lsp.wait_response(request))


@pytest.mark.parametrize("source, expected", [
    ('const answer = 42\n', 'const answer: number = 42\n'),
    ('export const greeting = "hello"\n', 'export const greeting: string = "hello"\n'),
    ('const flags = [true, false]\n', 'const flags: Array<boolean> = [true, false]\n'),
    ('const /* keep */ answer = 42\n', 'const /* keep */ answer: number = 42\n'),
])
def test_inferred_annotation_rechecks_unsaved_source(lsp, source, expected):
    assert not open_doc(lsp, URI, source).errors
    action = next(a for a in annotations(lsp, URI)
                  if a["title"] == "Add inferred type annotation")
    assert action["kind"] == "refactor.rewrite"
    fixed = apply_action(source, URI, action)
    assert fixed == expected
    assert not open_doc(lsp, URI, fixed).errors
    assert annotations(lsp, URI, only=["refactor"]) == []


@pytest.mark.parametrize("source", [
    'const answer: number = 42\n',
    'const identity = (x) => x\n',
    'const (left, right) = (1, 2)\n',
    'const broken = absent()\n',
    'const result = if "yes" { 1 } else { 0 }\n',
])
def test_annotation_refuses_unrepresentable_or_invalid_bindings(lsp, source):
    open_doc(lsp, URI, source)
    assert annotations(lsp, URI, only=["refactor.rewrite"]) == []


def test_annotation_respects_kind_and_selection(lsp):
    open_doc(lsp, URI, 'const answer = 42\n\n')
    assert annotations(lsp, URI, only=["quickfix"]) == []
    assert annotations(lsp, URI, line=1, only=["refactor"]) == []


def test_annotation_checks_its_binding_without_blocking_on_unrelated_errors(lsp):
    source = 'const answer = 42\nconst broken = absent()\n'
    assert open_doc(lsp, URI, source).errors
    action = next(a for a in annotations(lsp, URI, only=["refactor.rewrite"])
                  if a["title"] == "Add inferred type annotation")
    assert apply_action(source, URI, action) == source.replace("answer =", "answer: number =")


def test_import_uses_unsaved_export_snapshot(lsp, tmp_path):
    module = tmp_path / "helper.tg"
    module.write_text('export fn outdated(): number { 1 }\n')
    open_doc(lsp, module.as_uri(), 'export fn current(): number { 2 }\n')
    uri = (tmp_path / "consumer.tg").as_uri()
    source = 'const answer = current()\n'
    diagnostics = open_doc(lsp, uri, source).all
    diagnostic = next(d for d in diagnostics if 'is not defined' in d['message'])
    action = next(a for a in actions_for(lsp, uri, diagnostic, only=["quickfix"])
                  if a['title'].startswith('Import `current`'))
    fixed = apply_action(source, uri, action)
    assert 'from "./helper.tg"' in fixed
    assert not open_doc(lsp, uri, fixed).errors
    # The published diagnostic no longer describes this buffer.
    assert actions_for(lsp, uri, diagnostic, only=["quickfix"]) == []


def test_common_annotation_mismatch_fix_preserves_comment(lsp):
    source = 'const answer: number /* preserve */ = "hello"\n'
    diagnostic = next(d for d in open_doc(lsp, URI, source).all
                      if 'binding annotation' in d['message'])
    for action in actions_for(lsp, URI, diagnostic, only=["quickfix"]):
        if action['title'] == 'Change type to `string`':
            fixed = apply_action(source, URI, action)
            assert '/* preserve */' in fixed
            assert not open_doc(lsp, URI, fixed).errors


def test_common_collection_annotation_mismatch_fix(lsp):
    source = 'const flags: number = [true, false]\n'
    diagnostic = next(d for d in open_doc(lsp, URI, source).all
                      if 'binding annotation' in d['message'])
    action = next(a for a in actions_for(lsp, URI, diagnostic, only=["quickfix"])
                  if a['title'] == 'Change type to `Array<boolean>`')
    fixed = apply_action(source, URI, action)
    assert fixed == 'const flags: Array<boolean> = [true, false]\n'
    assert not open_doc(lsp, URI, fixed).errors


def test_annotation_selection_end_is_exclusive(lsp):
    source = 'const a = 1\nconst b = 2\n'
    assert not open_doc(lsp, URI, source).errors
    request = lsp.send("textDocument/codeAction", {
        "textDocument": {"uri": URI},
        "range": {"start": {"line": 0, "character": 0},
                  "end": {"line": 1, "character": 0}},
        "context": {"diagnostics": [], "only": ["refactor.rewrite"]},
    })
    actions = result_list(lsp.wait_response(request))
    assert [apply_action(source, URI, action) for action in actions] == [
        'const a: number = 1\nconst b = 2\n',
    ]
    cursor_actions = annotations(lsp, URI, line=1, only=["refactor.rewrite"])
    assert [apply_action(source, URI, action) for action in cursor_actions] == [
        'const a = 1\nconst b: number = 2\n',
    ]


def test_third_party_diagnostics_do_not_suppress_tangi_fix(lsp):
    source = 'const answer: number = "hello"\n'
    diagnostic = next(d for d in open_doc(lsp, URI, source).all
                      if 'binding annotation' in d['message'])
    linter = {"range": diagnostic["range"], "message": "prefer another name",
              "source": "external-linter", "severity": 2}
    request = lsp.send("textDocument/codeAction", {
        "textDocument": {"uri": URI},
        "range": diagnostic["range"],
        "context": {"diagnostics": [diagnostic, linter], "only": ["quickfix"]},
    })
    action = next(a for a in result_list(lsp.wait_response(request))
                  if a["title"] == "Change type to `string`")
    fixed = apply_action(source, URI, action)
    assert fixed == 'const answer: string = "hello"\n'
    assert not open_doc(lsp, URI, fixed).errors
