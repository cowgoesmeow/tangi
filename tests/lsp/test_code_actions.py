"""Tests for textDocument/codeAction."""

import pytest

from .conftest import URI, LspClient, result_list, open_doc
from . import fixtures as F


ACTION_CAPABILITIES = {
    "workspace": {"workspaceEdit": {"documentChanges": True}},
    "textDocument": {"codeAction": {"disabledSupport": True}},
}


@pytest.fixture(scope="module")
def lsp(request):
    """Only this module opts into versioned edits and disabled-action guidance."""
    client = LspClient(request.config.getoption("--tangi-bin"))
    client.init_response = client.initialize(ACTION_CAPABILITIES)
    yield client
    client.shutdown()


class TestCodeActions:
    def test_public_return_quickfix_uses_checked_annotation(self, lsp):
        result = open_doc(lsp, URI, F.CODE_ACTION)
        actions = result_list(lsp.code_action(URI, 0, diagnostics=result.all))
        [fix] = actions
        assert fix["diagnostics"][0]["code"] == "W012"
        [change] = fix["edit"]["documentChanges"]
        assert change["textDocument"]["uri"] == URI
        [edit] = change["edits"]
        assert edit["newText"] == ": number"

    def test_valid_code_no_actions(self, lsp):
        open_doc(lsp, URI, F.SIMPLE)
        request = lsp.send("textDocument/codeAction", {
            "textDocument": {"uri": URI},
            "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 0}},
            "context": {"diagnostics": [], "only": ["quickfix"]},
        })
        actions = result_list(lsp.wait_response(request))
        assert len(actions) == 0, f"Got {len(actions)} unexpected actions"


def actions_for(lsp, uri, diagnostic, **context):
    request = lsp.send("textDocument/codeAction", {
        "textDocument": {"uri": uri},
        "range": diagnostic["range"],
        "context": {"diagnostics": [diagnostic], **context},
    })
    return result_list(lsp.wait_response(request))


def apply_action(source, uri, action):
    lines = source.splitlines(keepends=True)
    def offset(position):
        prefix = "".join(lines[:position["line"]])
        line = lines[position["line"]]
        units = position["character"]
        consumed = 0
        for index, character in enumerate(line):
            if consumed == units:
                return len(prefix) + index
            consumed += len(character.encode("utf-16-le")) // 2
        return len(prefix) + len(line)
    if "documentChanges" in action["edit"]:
        changes = action["edit"]["documentChanges"]
        assert len(changes) == 1
        assert changes[0]["textDocument"]["uri"] == uri
        assert isinstance(changes[0]["textDocument"]["version"], int)
        edits = changes[0]["edits"]
    else:
        edits = action["edit"]["changes"][uri]
    for edit in sorted(edits, key=lambda e: offset(e["range"]["start"]), reverse=True):
        start, end = offset(edit["range"]["start"]), offset(edit["range"]["end"])
        source = source[:start] + edit["newText"] + source[end:]
    return source


def test_type_correction_rechecks(lsp):
    source = 'const value: number = "hello"\n'
    diagnostics = open_doc(lsp, URI, source).all
    diagnostic = next(d for d in diagnostics if "binding annotation" in d["message"])
    actions = actions_for(lsp, URI, diagnostic)
    action = next(a for a in actions if a["title"] == 'Change type to `"hello"`')
    fixed = apply_action(source, URI, action)
    assert 'value: "hello"' in fixed
    assert not open_doc(lsp, URI, fixed).errors
    assert actions_for(lsp, URI, diagnostic) == []


def test_missing_import_rechecks_and_unused_removal_preserves_sibling(lsp, tmp_path):
    module = tmp_path / "helpers.tg"
    module.write_text("export fn useful(): number { 1 }\nexport fn spare(): number { 2 }\n")
    open_doc(lsp, module.as_uri(), module.read_text())
    uri = (tmp_path / "main.tg").as_uri()
    source = "const answer = useful()\n"
    diagnostic = next(d for d in open_doc(lsp, uri, source).all if "is not defined" in d["message"])
    action = next(a for a in actions_for(lsp, uri, diagnostic) if a["title"].startswith("Import `useful`"))
    fixed = apply_action(source, uri, action)
    assert not open_doc(lsp, uri, fixed).errors
    source = 'import { spare, useful } from "./helpers.tg"\nconst answer = useful()\n'
    diagnostic = next(d for d in open_doc(lsp, uri, source).all if "unused import `spare`" in d["message"])
    fixed = apply_action(source, uri, actions_for(lsp, uri, diagnostic)[0])
    assert 'import { useful }' in fixed
    assert not open_doc(lsp, uri, fixed).errors


def test_generate_boolean_match_branch(lsp):
    source = "fn choose(value: boolean): number { match value { true -> 1 } }\n"
    diagnostic = next(d for d in open_doc(lsp, URI, source).all if "non-exhaustive" in d["message"])
    action = actions_for(lsp, URI, diagnostic)[0]
    fixed = apply_action(source, URI, action)
    assert "false -> todo" in fixed
    assert "true -> todo" not in fixed
    assert not any("non-exhaustive" in d["message"] for d in open_doc(lsp, URI, fixed).all)
    assert actions_for(lsp, URI, diagnostic, only=["refactor"]) == []


def test_rename_rejects_discard(lsp):
    open_doc(lsp, URI, "const value = 1\nconst result = value + 1\n")
    response = lsp.rename(URI, 0, 5, "_")
    assert response["error"]["code"] == -32602


def test_generate_constructor_match_branches(lsp):
    source = """enum Choice { A, B(number), C { name: string }, }
fn choose(value: Choice): number {
    match value { A -> 1 }
}
"""
    diagnostic = next(d for d in open_doc(lsp, URI, source).all if "non-exhaustive" in d["message"])
    actions = actions_for(lsp, URI, diagnostic)
    assert actions
    fixed = apply_action(source, URI, actions[0])
    assert "B(_) -> todo" in fixed
    assert "C { name: _ } -> todo" in fixed
    remaining = open_doc(lsp, URI, fixed).all
    assert not any(d.get("severity") == 1 for d in remaining), remaining


@pytest.mark.parametrize("declaration,subject,arms,generated,covered", [
    ("", "Option<boolean>", "Some(true) -> 1, None -> 0", "Some(_) -> todo", "None -> todo"),
    ("", "Option<boolean>", "Some(true) -> 1, Some(false) -> 2", "None -> todo", "Some(_) -> todo"),
    ("enum Reply<T> { Ready(T), Missing, }\n", "Reply<boolean>", "Ready(true) -> 1, Ready(false) -> 2", "Missing -> todo", "Ready(_) -> todo"),
    ("enum Choice { Ready(boolean), Done, }\n", "Choice", "Ready(true) -> 1, Done -> 0", "Ready(_) -> todo", "Done -> todo"),
    ("enum Choice { Ready { active: boolean }, Done, }\n", "Choice", "Ready { active: true } -> 1, Done -> 0", "Ready { active: _ } -> todo", "Done -> todo"),
    ("enum Choice { Ready(boolean), Done, }\n", "Choice", "Ready(true) -> 1, Ready(false) -> 2", "Done -> todo", "Ready(_) -> todo"),
    ("enum Choice { Ready(Option<boolean>), Done, }\n", "Choice", "Ready(Some(true)) -> 1, Done -> 0", "Ready(_) -> todo", "Done -> todo"),
    ("", "boolean", "true when false -> 1, false -> 0", "true -> todo", "false -> todo"),
    ('type Choice = "yes" | "no"\n', "Choice", '"yes" when false -> 1, "no" -> 0', '"yes" -> todo', '"no" -> todo'),
])
def test_missing_match_branches_cover_restrictive_payloads(lsp, declaration, subject, arms, generated, covered):
    source = f"{declaration}fn choose(value: {subject}): number {{ match value {{ {arms} }} }}\n"
    diagnostic = next(d for d in open_doc(lsp, URI, source).errors if "non-exhaustive" in d["message"])
    action = next(a for a in actions_for(lsp, URI, diagnostic) if a["title"] == "Generate missing match branches")
    fixed = apply_action(source, URI, action)
    assert generated in fixed
    assert covered not in fixed
    assert not open_doc(lsp, URI, fixed).errors


def test_unused_import_keeps_separator_comment(lsp, tmp_path):
    module = tmp_path / "comment_helpers.tg"
    module.write_text("export const spare = 1\nexport const useful = 2\n")
    open_doc(lsp, module.as_uri(), module.read_text())
    uri = (tmp_path / "comment_main.tg").as_uri()
    source = 'import { spare, // keep\n useful } from "./comment_helpers.tg"\nconst answer = useful\n'
    diagnostics = open_doc(lsp, uri, source).all
    unused = next(d for d in diagnostics if "unused import `spare`" in d["message"])
    assert actions_for(lsp, uri, unused) == []


def test_return_type_correction_rechecks(lsp):
    source = 'fn greet(): number { "hello" }\n'
    diagnostic = next(d for d in open_doc(lsp, URI, source).all if "expected return type" in d["message"])
    action = next(a for a in actions_for(lsp, URI, diagnostic) if a["title"] == "Change type to `string`")
    fixed = apply_action(source, URI, action)
    assert "greet(): string {" in fixed
    assert not open_doc(lsp, URI, fixed).errors


@pytest.mark.parametrize("comment", ["/* keep */ ", "// keep\n "])
def test_unused_only_import_preserves_comments(lsp, tmp_path, comment):
    module = tmp_path / "only_helpers.tg"
    module.write_text("export const spare = 1\n")
    open_doc(lsp, module.as_uri(), module.read_text())
    uri = (tmp_path / "only_main.tg").as_uri()
    source = f'import {{ {comment}spare }} from "./only_helpers.tg"\n'
    diagnostics = open_doc(lsp, uri, source).all
    unused = next(d for d in diagnostics if "unused import `spare`" in d["message"])
    assert actions_for(lsp, uri, unused) == []


@pytest.mark.parametrize("relative", [".hidden.tg", "nested/helper.tg", "../other/helper.tg"])
def test_import_paths_recheck(lsp, tmp_path, relative):
    base = tmp_path / "app"
    base.mkdir()
    module = base / relative
    module.parent.mkdir(parents=True, exist_ok=True)
    module.write_text("export const imported_value = 1\n")
    open_doc(lsp, module.resolve().as_uri(), module.read_text())
    uri = (base / "main.tg").as_uri()
    source = "const answer = imported_value\n"
    diagnostic = next(d for d in open_doc(lsp, uri, source).all if "is not defined" in d["message"])
    expected = relative if relative.startswith("../") else f"./{relative}"
    action = next(a for a in actions_for(lsp, uri, diagnostic) if f"`{expected}`" in a["title"])
    fixed = apply_action(source, uri, action)
    assert f'from "{expected}"' in fixed
    assert not open_doc(lsp, uri, fixed).errors


@pytest.mark.parametrize("specifiers", [
    "spare /* keep */, useful",
    "useful, spare /* keep */",
    "spare // keep\n, useful",
])
def test_unused_specifier_preserves_its_comments(lsp, tmp_path, specifiers):
    module = tmp_path / "specifier_helpers.tg"
    module.write_text("export const spare = 1\nexport const useful = 2\n")
    open_doc(lsp, module.as_uri(), module.read_text())
    uri = (tmp_path / "specifier_main.tg").as_uri()
    source = f'import {{ {specifiers} }} from "./specifier_helpers.tg"\nconst answer = useful\n'
    diagnostics = open_doc(lsp, uri, source).all
    unused = next(d for d in diagnostics if "unused import `spare`" in d["message"])
    assert actions_for(lsp, uri, unused) == []


@pytest.mark.parametrize("tail", [", /* keep */ ", " /* keep */ ", ", // keep\n ", " // keep\n "])
def test_match_fix_preserves_trailing_comments(lsp, tail):
    source = f"fn choose(value: boolean): number {{ match value {{ true -> 1{tail}}} }}\n"
    diagnostic = next(d for d in open_doc(lsp, URI, source).all if "non-exhaustive" in d["message"])
    fixed = apply_action(source, URI, actions_for(lsp, URI, diagnostic)[0])
    assert "keep" in fixed
    assert "false -> todo" in fixed
    assert not open_doc(lsp, URI, fixed).errors


@pytest.mark.parametrize("literal", [
    r'"a\"b"', r'"a\\b"', r'"a\nb"', '"a`b"', '"😃"',
    r'"\u{8}"', r'"\u{c}"', r'"\\b"', r'"\\f"',
])
def test_match_fix_escapes_string_union_values(lsp, literal):
    source = f'type Choice = "covered" | {literal}\nfn choose(value: Choice): number {{ match value {{ "covered" -> 1 }} }}\n'
    diagnostic = next(d for d in open_doc(lsp, URI, source).all if "non-exhaustive" in d["message"])
    fixed = apply_action(source, URI, actions_for(lsp, URI, diagnostic)[0])
    assert f"{literal} -> todo" in fixed
    assert not open_doc(lsp, URI, fixed).errors


def test_stale_mismatch_does_not_replace_valid_alias(lsp):
    source = "type Amount = number\nconst value: string = 1\n"
    diagnostic = next(d for d in open_doc(lsp, URI, source).all if "binding annotation" in d["message"])
    assert actions_for(lsp, URI, diagnostic)
    fixed = source.replace("value: string", "value: Amount")
    assert not open_doc(lsp, URI, fixed).errors
    assert actions_for(lsp, URI, diagnostic) == []


def test_stale_return_mismatch_does_not_replace_valid_alias(lsp):
    source = "type Amount = number\nfn value(): string { 1 }\n"
    diagnostic = next(d for d in open_doc(lsp, URI, source).all if "expected return type" in d["message"])
    assert actions_for(lsp, URI, diagnostic)
    fixed = source.replace(": string", ": Amount")
    assert not open_doc(lsp, URI, fixed).errors
    assert actions_for(lsp, URI, diagnostic) == []


@pytest.mark.parametrize("typo", ["coun", "coutn"])
def test_spelling_correction_is_versioned_and_rechecks(lsp, typo):
    source = f'// keep λ😀\nconst count = 1\nconst answer = {typo} + 1\n'
    diagnostic = next(d for d in open_doc(lsp, URI, source).errors if "is not defined" in d["message"])
    action = next(a for a in actions_for(lsp, URI, diagnostic) if a["title"] == "Replace with `count`")
    fixed = apply_action(source, URI, action)
    assert fixed == source.replace(f"{typo} +", "count +")
    assert not open_doc(lsp, URI, fixed).errors
    assert actions_for(lsp, URI, diagnostic) == []


@pytest.mark.parametrize("source", [
    'const count = 1\nconst coin = 2\nconst answer = coun\n',
    'const count = 1\nconst couth = 2\nconst answer = coutn\n',
])
def test_ambiguous_spelling_is_not_automated(lsp, source):
    diagnostic = next(d for d in open_doc(lsp, URI, source).errors if "is not defined" in d["message"])
    assert not any(a["title"].startswith("Replace with") for a in actions_for(lsp, URI, diagnostic))


@pytest.mark.parametrize("typo", ["coun", "coutn"])
def test_invalid_spelling_correction_is_withheld(lsp, typo):
    source = f'const count = 1\nconst answer = {typo}("wrong")\n'
    diagnostic = next(d for d in open_doc(lsp, URI, source).errors if "is not defined" in d["message"])
    assert actions_for(lsp, URI, diagnostic) == []


@pytest.mark.parametrize("typo", ["coun", "coutn"])
def test_record_field_correction_applies_and_rechecks(lsp, typo):
    source = f'// λ😀 keep\nstruct Stats {{ count: number }}\nconst stats = Stats {{ count: 1 }}\nconst answer = stats.{typo} + 1\n'
    diagnostic = next(d for d in open_doc(lsp, URI, source).errors if "has no field" in d["message"])
    assert "did you mean field `count`?" in diagnostic["message"]
    action = next(a for a in actions_for(lsp, URI, diagnostic) if a["title"] == "Replace field with `count`")
    fixed = apply_action(source, URI, action)
    assert fixed == source.replace(f".{typo}", ".count")
    assert not open_doc(lsp, URI, fixed).errors
    assert actions_for(lsp, URI, diagnostic) == []


@pytest.mark.parametrize("source", [
    "struct Stats { count: number, couth: number }\nconst stats = Stats { count: 1, couth: 2 }\nconst answer = stats.coutn\n",
    "struct Stats { total: number }\nstruct Other { count: number }\nconst stats = Stats { total: 1 }\nconst answer = stats.coutn\n",
    "struct Stats { count: number }\nconst stats = Stats { count: 1 }\nconst answer = stats.coutn(1)\n",
])
def test_record_field_correction_refuses_ambiguous_wrong_receiver_or_invalid_use(lsp, source):
    diagnostic = next(d for d in open_doc(lsp, URI, source).errors if "has no field" in d["message"])
    assert not any(a["title"].startswith("Replace field") for a in actions_for(lsp, URI, diagnostic))


def test_stale_record_field_correction_rechecks_receiver(lsp, tmp_path):
    dependency = tmp_path / "stats.tg"
    dependency.write_text("export struct Stats { count: number }\n")
    uri = (tmp_path / "main.tg").as_uri()
    source = 'import { Stats } from "./stats.tg"\nfn read(stats: Stats): number { stats.coutn }\n'
    diagnostic = next(d for d in open_doc(lsp, uri, source).errors if "has no field" in d["message"])
    dependency.write_text("export struct Stats { couth: number }\n")
    assert actions_for(lsp, uri, diagnostic) == []


@pytest.mark.parametrize("definition,expression", [
    ("export function stats(): { rate: number; 'rate-2024': number } { return { rate: 1, 'rate-2024': 2 }; }", "value.rate + value.rate2024"),
    ("export function stats(): { count: number; couth: number } { return { count: 1, couth: 2 }; }", "value.count + value.coutn"),
])
def test_foreign_record_keys_and_partial_projections_are_not_fixed(lsp, tmp_path, definition, expression):
    (tmp_path / "stats.ts").write_text(definition)
    uri = (tmp_path / "main.tg").as_uri()
    source = f'import {{ stats }} from "./stats.ts"\nfn run(): number {{ const value = stats()\n{expression} }}\n'
    diagnostic = next(d for d in open_doc(lsp, uri, source).errors if "has no field" in d["message"])
    assert "did you mean field" not in diagnostic["message"]
    assert not any(a["title"].startswith("Replace field") for a in actions_for(lsp, uri, diagnostic))


@pytest.mark.parametrize("literal", ["true", "false"])
def test_quoted_boolean_condition_fix(lsp, literal):
    source = f'const label = if false {{ "é" }} else if "{literal}" {{ "yes" }} else {{ "no" }}\n'
    diagnostic = next(d for d in open_doc(lsp, URI, source).errors if "if condition" in d["message"])
    action = next(a for a in actions_for(lsp, URI, diagnostic) if a["title"] == f"Use boolean `{literal}`")
    fixed = apply_action(source, URI, action)
    assert fixed == source.replace(f'"{literal}"', literal)
    assert not open_doc(lsp, URI, fixed).errors


def test_ordinary_string_condition_needs_a_decision(lsp):
    source = 'const result = if "yes" { 1 } else { 0 }\n'
    diagnostic = next(d for d in open_doc(lsp, URI, source).errors if "if condition" in d["message"])
    assert "compare the string" in diagnostic["message"]
    assert not any("edit" in a for a in actions_for(lsp, URI, diagnostic))


def test_redundant_try_operator_rechecks(lsp):
    source = 'fn count(): Option<number> { Some(1?) }\n'
    diagnostic = next(d for d in open_doc(lsp, URI, source).errors if "can only be used on" in d["message"])
    action = next(a for a in actions_for(lsp, URI, diagnostic) if a["title"] == "Remove `?` from a plain value")
    fixed = apply_action(source, URI, action)
    assert fixed == source.replace("1?", "1")
    assert not open_doc(lsp, URI, fixed).errors


def test_unresolved_operand_is_not_a_plain_value(lsp):
    source = "fn f(): Option<number> { missing? }\n"
    diagnostics = open_doc(lsp, URI, source).errors
    assert any("`missing` is not defined" in d["message"] for d in diagnostics)
    diagnostic = next(d for d in diagnostics if "can only be used on" in d["message"])
    assert not any(a["title"] == "Remove `?` from a plain value" for a in actions_for(lsp, URI, diagnostic))


def test_missing_branches_explain_concrete_cases_without_guessing_results(lsp):
    source = "fn choose(value: boolean): number { match value { true -> 1 } }\n"
    diagnostic = next(d for d in open_doc(lsp, URI, source).errors if "non-exhaustive" in d["message"])
    guidance = next(a for a in actions_for(lsp, URI, diagnostic) if a["title"] == "Handle missing match branches")
    assert "false" in guidance["disabled"]["reason"]
    assert "edit" not in guidance


def test_option_result_guidance_preserves_error_handling_choice(lsp):
    source = 'fn value(): Result<number, string> { Some(1)? }\n'
    diagnostic = next(d for d in open_doc(lsp, URI, source).errors if "cannot propagate" in d["message"])
    guidance = next(a for a in actions_for(lsp, URI, diagnostic) if a["title"] == "Handle Option/Result explicitly")
    assert "Option" in guidance["disabled"]["reason"]
    assert "Result" in guidance["disabled"]["reason"]
    assert "Err(error)" in guidance["disabled"]["reason"]
    assert "edit" not in guidance


def test_explicit_import_and_spelling_choices_are_both_preserved(lsp, tmp_path):
    module = tmp_path / "counters.tg"
    module.write_text("export const coun = 2\n")
    open_doc(lsp, module.as_uri(), module.read_text())
    uri = (tmp_path / "main.tg").as_uri()
    source = "const count = 1\nconst answer = coun\n"
    diagnostic = next(d for d in open_doc(lsp, uri, source).errors if "is not defined" in d["message"])
    actions = actions_for(lsp, uri, diagnostic)
    for prefix in ["Replace with `count`", "Import `coun`"]:
        action = next(a for a in actions if a["title"].startswith(prefix))
        assert not open_doc(lsp, uri, apply_action(source, uri, action)).errors


def test_spelling_fix_survives_unrelated_error_and_shifts_its_range(lsp):
    source = '// λ😀\nconst count = 1\nconst a = (coun, missing)\n'
    diagnostic = next(d for d in open_doc(lsp, URI, source).errors if "`coun`" in d["message"])
    action = next(a for a in actions_for(lsp, URI, diagnostic) if a["title"] == "Replace with `count`")
    fixed = apply_action(source, URI, action)
    remaining = open_doc(lsp, URI, fixed).errors
    assert len(remaining) == 1
    assert "`missing` is not defined" in remaining[0]["message"]
    assert fixed == source.replace("coun,", "count,")


def test_match_fix_survives_unrelated_error(lsp):
    source = "fn choose(value: boolean): number { match value { true -> 1 } }\nconst b = missing\n"
    diagnostic = next(d for d in open_doc(lsp, URI, source).errors if "non-exhaustive" in d["message"])
    action = next(a for a in actions_for(lsp, URI, diagnostic) if a["title"] == "Generate missing match branches")
    remaining = open_doc(lsp, URI, apply_action(source, URI, action)).errors
    assert len(remaining) == 1
    assert "`missing` is not defined" in remaining[0]["message"]


def test_unused_import_fix_survives_unrelated_error(lsp, tmp_path):
    module = tmp_path / "helpers.tg"
    module.write_text("export const spare = 1\n")
    open_doc(lsp, module.as_uri(), module.read_text())
    uri = (tmp_path / "main.tg").as_uri()
    source = 'import { spare } from "./helpers.tg"\nconst b = missing\n'
    diagnostic = next(d for d in open_doc(lsp, uri, source).all if "unused import `spare`" in d["message"])
    action = next(a for a in actions_for(lsp, uri, diagnostic) if a["title"] == "Remove unused import")
    remaining = open_doc(lsp, uri, apply_action(source, uri, action)).errors
    assert len(remaining) == 1
    assert "`missing` is not defined" in remaining[0]["message"]


def test_callable_reexport_import_action_is_preserved(lsp, tmp_path):
    leaf = tmp_path / "leaf.tg"
    leaf.write_text("export fn shared(): number { 1 }\n")
    facade = tmp_path / "facade.tg"
    facade.write_text('export { shared as renamed } from "./leaf"\n')
    open_doc(lsp, leaf.as_uri(), leaf.read_text())
    open_doc(lsp, facade.as_uri(), facade.read_text())
    uri = (tmp_path / "main.tg").as_uri()
    source = "const answer = renamed()\n"
    diagnostic = next(d for d in open_doc(lsp, uri, source).errors if "is not defined" in d["message"])
    action = next(a for a in actions_for(lsp, uri, diagnostic) if a["title"] == "Import `renamed` from `./facade.tg`")
    assert not open_doc(lsp, uri, apply_action(source, uri, action)).errors


@pytest.mark.parametrize("capabilities,versioned,disabled", [
    ({}, False, False),
    ({"workspace": {"workspaceEdit": {"documentChanges": False}}}, False, False),
    ({"workspace": {"workspaceEdit": {"documentChanges": True}}}, True, False),
    ({"textDocument": {"codeAction": {"disabledSupport": True}}}, False, True),
    (ACTION_CAPABILITIES, True, True),
])
def test_client_code_action_capabilities(request, capabilities, versioned, disabled):
    client = LspClient(request.config.getoption("--tangi-bin"))
    try:
        client.initialize(capabilities)
        source = "const count = 1\nconst a = coun\n"
        diagnostic = next(d for d in open_doc(client, URI, source).errors if "is not defined" in d["message"])
        action = next(a for a in actions_for(client, URI, diagnostic) if a["title"] == "Replace with `count`")
        if versioned:
            assert "changes" not in action["edit"]
        else:
            assert "documentChanges" not in action["edit"]
            assert action["edit"]["changes"][URI][0]["newText"] == "count"
        fixed = apply_action(source, URI, action)
        assert not open_doc(client, URI, fixed).errors
        source = "fn choose(value: boolean): number { match value { true -> 1 } }\n"
        diagnostic = next(d for d in open_doc(client, URI, source).errors if "non-exhaustive" in d["message"])
        actions = actions_for(client, URI, diagnostic)
        assert any("disabled" in action for action in actions) == disabled
        assert any(action["title"] == "Generate missing match branches" for action in actions)
    finally:
        client.shutdown()


@pytest.mark.parametrize("params", ["count: number", "count: number, coin: number"])
@pytest.mark.parametrize("reverse", [False, True])
@pytest.mark.parametrize("call", ["", "()"])
def test_import_cannot_choose_for_another_occurrence(lsp, tmp_path, params, reverse, call):
    helper = tmp_path / "helper.tg"
    helper.write_text("export fn coun(): number { 2 }\n" if call else "export const coun = 2\n")
    open_doc(lsp, helper.as_uri(), helper.read_text())
    first = f"fn first({params}): number {{ coun{call} }}\n"
    second = f"fn second(): number {{ coun{call} }}\n"
    source = second + first if reverse else first + second
    uri = (tmp_path / "main.tg").as_uri()
    diagnostics = open_doc(lsp, uri, source).errors
    second_line = 0 if reverse else 1
    diagnostic = next(d for d in diagnostics if "`coun` is not defined" in d["message"]
                      and d["range"]["start"]["line"] == second_line)
    assert not any(a["title"].startswith("Import `coun`")
                   for a in actions_for(lsp, uri, diagnostic))
    if call:
        # A checked, explicit choice at this occurrence need not choose for another.
        first_diagnostic = next(d for d in diagnostics if "`coun` is not defined" in d["message"]
                               and d["range"]["start"]["line"] != second_line)
        action = next(a for a in actions_for(lsp, uri, first_diagnostic)
                      if a["title"] == "Import `coun` from `./helper.tg`")
        assert not open_doc(lsp, uri, apply_action(source, uri, action)).errors


def test_stale_plain_try_action_does_not_remove_new_valid_propagation(lsp, tmp_path):
    dependency = tmp_path / "dependency.tg"
    dependency.write_text("export fn value(): number { 1 }\n")
    uri = (tmp_path / "main.tg").as_uri()
    source = 'import { value } from "./dependency.tg"\nfn run(): Option<number> { const x = value()?\nSome(1) }\n'
    diagnostic = next(d for d in open_doc(lsp, uri, source).errors
                      if "can only be used on" in d["message"])
    assert any(a["title"] == "Remove `?` from a plain value"
               for a in actions_for(lsp, uri, diagnostic))
    # No watcher notification and no dependency overlay: only fresh reanalysis sees this.
    dependency.write_text("export fn value(): Option<number> { None }\n")
    assert actions_for(lsp, uri, diagnostic) == []
    assert not open_doc(lsp, uri, source).errors


@pytest.mark.parametrize("source,needle,title", [
    ("const count = 1\nconst answer = coun\n", "is not defined", "Replace with `count`"),
    ("const answer = useful()\n", "is not defined", "Import `useful` from `./helper.tg`"),
    ("fn wrapped(): Option<number> { Some(1?) }\n", "can only be used on", "Remove `?` from a plain value"),
])
def test_environment_prefixed_correction_actions(lsp, tmp_path, source, needle, title):
    (tmp_path / "tangi.jsonc").write_text('{"environments":{"server":"es","client":"es"}}')
    helper = tmp_path / "helper.tg"
    helper.write_text("export fn useful(): number { 2 }\n")
    open_doc(lsp, helper.as_uri(), helper.read_text())
    uri = (tmp_path / "main.server.tg").as_uri()
    diagnostic = next(d for d in open_doc(lsp, uri, source).errors if needle in d["message"])
    assert diagnostic["message"].startswith("[server] ")
    action = next(a for a in actions_for(lsp, uri, diagnostic) if a["title"] == title)
    fixed = apply_action(source, uri, action)
    assert not open_doc(lsp, uri, fixed).errors


@pytest.mark.parametrize("source,needle,guidance", [
    ("fn scale(count: number) { count }\nconst answer = scale(coutn: 2)\n",
     "unknown argument `coutn`", "did you mean argument `count`?"),
    ("fn scale(count: number) { count }\nconst answer = scale()\n",
     "missing required argument `count`", "provide `count: value`"),
    ("fn scale(count: number) { count }\nconst answer = scale(1, 2)\n",
     "expects at most 1 argument, found 2", "preserve any intended side effects"),
])
def test_call_guidance_has_cli_editor_parity_without_guessing_values(lsp, request, tmp_path, source, needle, guidance):
    import subprocess

    path = tmp_path / "main.tg"
    path.write_text(source)
    uri = path.as_uri()
    errors = open_doc(lsp, uri, source).errors
    assert len(errors) == 1, errors
    assert needle in errors[0]["message"]
    assert guidance in errors[0]["message"]
    actions = actions_for(lsp, uri, errors[0])
    advice = next(a for a in actions if a["title"] == "Reconcile call arguments")
    assert advice["disabled"]["reason"]
    assert "edit" not in advice
    binary = request.config.getoption("--tangi-bin")
    cli = subprocess.run([binary, "check", str(path)], capture_output=True, text=True)
    assert cli.returncode != 0
    assert needle in cli.stderr
    assert guidance in cli.stderr
    fixed = subprocess.run([binary, "check", str(path), "--fix"], capture_output=True, text=True)
    assert fixed.returncode != 0
    assert path.read_text() == source


@pytest.mark.parametrize("source,title,needle", [
    ("// keep λ😀\nconst answer = useful()\n", "Import `useful` from `./helpers.tg`", "is not defined"),
    ("// keep λ😀\nstruct Stats { count: number }\nconst stats = Stats { count: 1 }\nconst answer = stats.coutn + 1\n",
     "Replace field with `count`", "did you mean field `count`?"),
])
def test_safe_import_and_field_fixes_have_cli_editor_parity(lsp, request, tmp_path, source, title, needle):
    import subprocess

    helper = tmp_path / "helpers.tg"
    helper.write_text("export fn useful(): number { 1 }\n")
    open_doc(lsp, helper.as_uri(), helper.read_text())
    path = tmp_path / "main.tg"
    path.write_text(source)
    uri = path.as_uri()
    diagnostic = next(d for d in open_doc(lsp, uri, source).errors if needle in d["message"])
    if "is not defined" in diagnostic["message"]:
        assert 'import { useful } from "./module.tg"' in diagnostic["message"]
        assert "must be exported" in diagnostic["message"]
    else:
        assert "keeping the receiver unchanged" in diagnostic["message"]
        assert "must belong to `Stats`" in diagnostic["message"]
    action = next(a for a in actions_for(lsp, uri, diagnostic) if a["title"] == title)
    editor_fixed = apply_action(source, uri, action)
    cli = subprocess.run(
        [request.config.getoption("--tangi-bin"), "check", str(tmp_path), "--fix"],
        capture_output=True, text=True,
    )
    assert cli.returncode == 0, cli.stderr
    assert path.read_text() == editor_fixed
    assert not open_doc(lsp, uri, editor_fixed).errors


@pytest.mark.parametrize("call", [
    "scale(count: 1, coutn: 2)",
    "scale(1, coutn: 2)",
    "1 |> scale(coutn: 2)",
    "scale(coutn: 2, count: 1)",
])
def test_occupied_argument_is_not_suggested_and_unrelated_omission_remains(lsp, request, tmp_path, call):
    import subprocess

    source = f"fn scale(count: number, size: number) {{ count + size }}\nconst answer = {call}\n"
    path = tmp_path / "main.tg"
    path.write_text(source)
    errors = open_doc(lsp, path.as_uri(), source).errors
    unknown = next(d for d in errors if "unknown argument `coutn`" in d["message"])
    assert "did you mean argument `count`?" not in unknown["message"]
    assert "unfilled parameter label: `size`" in unknown["message"]
    assert any("missing required argument `size`" in d["message"] for d in errors), errors
    assert len(errors) == 2, errors
    cli = subprocess.run(
        [request.config.getoption("--tangi-bin"), "check", str(path), "--fix"],
        capture_output=True, text=True,
    )
    assert cli.returncode != 0
    assert "did you mean argument `count`?" not in cli.stderr
    assert "missing required argument `size`" in cli.stderr
    assert path.read_text() == source


def test_argument_spelling_ignores_occupied_tie_but_preserves_unrelated_missing_slot(lsp):
    source = "fn scale(count: number, coin: number, size: number) { count + coin + size }\nconst answer = scale(coun: 2, count: 1)\n"
    errors = open_doc(lsp, URI, source).errors
    unknown = next(d for d in errors if "unknown argument `coun`" in d["message"])
    assert "did you mean argument `coin`?" in unknown["message"]
    assert not any("missing required argument `coin`" in d["message"] for d in errors), errors
    assert any("missing required argument `size`" in d["message"] for d in errors), errors


def test_unrelated_unknown_label_does_not_hide_required_arguments(lsp):
    source = "fn scale(count: number, size: number) { count + size }\nconst answer = scale(unrelated: 2)\n"
    errors = open_doc(lsp, URI, source).errors
    assert any("unknown argument `unrelated`" in d["message"] for d in errors)
    assert any("missing required argument `count`" in d["message"] for d in errors)
    assert any("missing required argument `size`" in d["message"] for d in errors)


def test_import_choices_are_stable_and_recheck_each_candidate(lsp, tmp_path):
    for name in ["z_helpers", "a_helpers"]:
        module = tmp_path / f"{name}.tg"
        module.write_text("export fn candidate377(): number { 1 }\n")
        open_doc(lsp, module.as_uri(), module.read_text())
    uri = (tmp_path / "main.tg").as_uri()
    source = "const answer = candidate377()\n"
    diagnostic = next(d for d in open_doc(lsp, uri, source).errors if "is not defined" in d["message"])
    imports = [a for a in actions_for(lsp, uri, diagnostic) if a["title"].startswith("Import `candidate377`")]
    assert [a["title"] for a in imports] == [
        "Import `candidate377` from `./a_helpers.tg`",
        "Import `candidate377` from `./z_helpers.tg`",
    ]
    for action in imports:
        assert not open_doc(lsp, uri, apply_action(source, uri, action)).errors
    assert actions_for(lsp, uri, diagnostic) == []


def test_missing_import_rechecks_changed_export(lsp, tmp_path):
    module = tmp_path / "helpers.tg"
    module.write_text("export fn removed377(): number { 1 }\n")
    open_doc(lsp, module.as_uri(), module.read_text())
    uri = (tmp_path / "main.tg").as_uri()
    source = "const answer = removed377()\n"
    diagnostic = next(d for d in open_doc(lsp, uri, source).errors if "is not defined" in d["message"])
    assert any(a["title"].startswith("Import `removed377`") for a in actions_for(lsp, uri, diagnostic))
    open_doc(lsp, module.as_uri(), "export fn renamed(): number { 1 }\n")
    assert not any(a["title"].startswith("Import `removed377`") for a in actions_for(lsp, uri, diagnostic))


def test_imported_nested_generic_coverage_keeps_completed_constructor(lsp, tmp_path):
    module = tmp_path / "choices.tg"
    module.write_text(
        "export enum Inner<T> { Present(T), Absent, }\n"
        "export enum Outer<T> { Wrapped(Inner<T>), Finished, }\n"
    )
    open_doc(lsp, module.as_uri(), module.read_text())
    uri = (tmp_path / "main.tg").as_uri()
    source = (
        'import { Outer, Inner } from "./choices.tg"\n'
        "fn choose(value: Outer<boolean>): number {\n"
        "    match value { Wrapped(Present(true)) -> 1, Wrapped(Present(false)) -> 2, Wrapped(Absent) -> 3 }\n"
        "}\n"
    )
    diagnostic = next(d for d in open_doc(lsp, uri, source).errors if "non-exhaustive" in d["message"])
    action = next(a for a in actions_for(lsp, uri, diagnostic) if a["title"] == "Generate missing match branches")
    fixed = apply_action(source, uri, action)
    assert "Finished -> todo" in fixed
    assert "Wrapped(_) -> todo" not in fixed
    assert not open_doc(lsp, uri, fixed).errors
    assert actions_for(lsp, uri, diagnostic) == []


def test_generic_callback_conflict_identifies_later_inference_evidence(lsp, request, tmp_path):
    import subprocess

    source = (
        "fn combine<T>(map: (number) -> T, value: T): T { value }\n"
        'const answer = combine((n) => "wrong", 1)\n'
    )
    path = tmp_path / "main.tg"
    path.write_text(source)
    diagnostic = next(d for d in open_doc(lsp, path.as_uri(), source).errors if "argument 1" in d["message"])
    assert "number" in diagnostic["message"] and "string" in diagnostic["message"]
    assert "argument 2 at 2:" in diagnostic["message"]
    assert "constrains a shared type variable" in diagnostic["message"]
    line = source.splitlines()[1]
    assert diagnostic["range"]["start"] == {"line": 1, "character": line.index("(n)")}
    assert diagnostic["range"]["end"] == {"line": 1, "character": line.index(", 1")}
    assert not any("edit" in a for a in actions_for(lsp, path.as_uri(), diagnostic))
    cli = subprocess.run(
        [request.config.getoption("--tangi-bin"), "check", str(path)],
        capture_output=True, text=True,
    )
    assert cli.returncode != 0
    assert "argument 1" in cli.stderr
    assert "argument 2 at 2:" in cli.stderr
    assert "number" in cli.stderr and "string" in cli.stderr


def test_imported_generic_named_variant_uses_declared_field_names(lsp, tmp_path):
    module = tmp_path / "events.tg"
    module.write_text("export enum Event<T> { Data { payload: T }, End, }\n")
    open_doc(lsp, module.as_uri(), module.read_text())
    uri = (tmp_path / "main.tg").as_uri()
    source = (
        'import { Event } from "./events.tg"\n'
        "fn choose(value: Event<boolean>): number { match value { End -> 0 } }\n"
    )
    diagnostic = next(d for d in open_doc(lsp, uri, source).errors if "non-exhaustive" in d["message"])
    action = next(a for a in actions_for(lsp, uri, diagnostic) if a["title"] == "Generate missing match branches")
    fixed = apply_action(source, uri, action)
    assert "Data { payload: _ } -> todo" in fixed
    assert not open_doc(lsp, uri, fixed).errors


def test_generic_conflict_does_not_blame_contextual_shorthand(lsp, request, tmp_path):
    import subprocess

    source = (
        "struct Box { count: number }\n"
        "fn combine<T>(map: (number) -> T, project: (T) -> number, value: T): T { value }\n"
        'const answer = combine((n) => "wrong", .count, Box { count: 1 })\n'
    )
    path = tmp_path / "main.tg"
    path.write_text(source)
    diagnostic = next(d for d in open_doc(lsp, path.as_uri(), source).errors if "argument 1" in d["message"])
    assert "argument 3 at 3:" in diagnostic["message"]
    assert "argument 2 at" not in diagnostic["message"]
    assert "constrains a shared type variable" in diagnostic["message"]
    cli = subprocess.run(
        [request.config.getoption("--tangi-bin"), "check", str(path)],
        capture_output=True, text=True,
    )
    assert cli.returncode != 0
    assert "argument 3 at 3:" in cli.stderr
    assert "argument 2 at" not in cli.stderr
