"""Tests for LSP diagnostics: valid files produce no errors, invalid files produce correct error codes."""

from pathlib import Path

import pytest

from .conftest import URI, open_doc
from . import fixtures as F


def test_uncalled_explorer_is_not_a_count(lsp):
    source = 'export fn count(): number { Model.explore }'
    assert "E001" in open_doc(lsp, URI, source).codes


def test_model_rejects_non_state_transitions(lsp):
    source = 'export fn verify() { Model.explore(3, 1, 0, (s, a) => true, (s) => s != 2) }'
    assert "E001" in open_doc(lsp, URI, source).codes
    assert not open_doc(lsp, URI, source.replace("=> true", "=> s + a")).errors


@pytest.mark.parametrize("call", ['Contract.requires(1, "positive")', 'Property.integers(1, 5, (x) => x + 1)'])
def test_contract_and_property_predicates_must_be_boolean(lsp, call):
    assert "E001" in open_doc(lsp, URI, "export fn verify() { " + call + " }").codes



def test_nullable_fallback_requires_nullable_output(lsp):
    source = "export fn update(x: Option<boolean>, old: boolean | null): boolean { x |> Option.unwrapOr(old) }"
    assert "E001" in open_doc(lsp, URI, source).codes
    assert not open_doc(lsp, URI, source.replace(": boolean {", ": boolean | null {")).errors



def test_bool_payload_is_not_a_whole_arm_capture(lsp):
    source = "export fn read(x: Option<boolean>) { match x { Some(enabled) -> enabled, None -> false } }"
    assert "W005" not in open_doc(lsp, URI, source).codes
    assert "W005" in open_doc(lsp, URI, "export fn read(x: boolean) { match x { typo -> false } }").codes


@pytest.mark.parametrize("wrapper,helper", [
    ("Option<number>", "Option.unwrapOr"),
    ("Result<number, string>", "Result.unwrapOr"),
])
def test_payload_fallback_guidance_points_to_wrong_argument(lsp, wrapper, helper):
    source = f"fn take(n: number) {{ n }}\nexport fn run(x: {wrapper}) {{ take(x) }}"
    error, = open_doc(lsp, URI, source).errors
    assert helper in error["message"] and "expected `number`" in error["message"], error
    assert error["range"]["start"] == {"line": 1, "character": source.splitlines()[1].rindex("x")}
    assert not open_doc(lsp, URI, source.replace("take(x)", f"take({helper}(x, 0))")).errors


@pytest.mark.parametrize("broken, replacement, message", [
    ('match "5" { 1..10 -> true, _ -> false }',
     'match 5 { 1..10 -> true, _ -> false }', "number range pattern used on type"),
    ('match 1 { x when "yes" -> x, _ -> 0 }',
     'match 1 { x when x > 0 -> x, _ -> 0 }', "match guard must be boolean"),
    ('match 1 { (a, b) -> 0 }', 'match (1, 2) { (a, b) -> 0 }',
     "tuple pattern used on non-tuple"),
    ('collect { const x = a? b? }', 'collect { const x = a? a? }',
     "collect has incompatible error types"),
])
def test_match_and_collect_diagnostics_clear_after_repair(lsp, broken, replacement, message):
    prefix = "fn run(a: Result<number, string>, b: Result<number, number>) {\n"
    errors = open_doc(lsp, URI, prefix + broken + "\n}").errors
    assert any(message in e["message"] and e["range"]["start"]["line"] == 1 for e in errors), errors
    assert not open_doc(lsp, URI, prefix + replacement + "\n}").errors


def test_foreign_callback_pipe_uses_preceding_return_type(lsp, tmp_path):
    (tmp_path / "sdk.ts").write_text("export function transform<T,U>(xs:T[], cb:(v:T)=>U):U[] { return xs.map(cb) }")
    uri = (tmp_path / "main.tg").as_uri()
    source = ('import { transform } from "./sdk"\n'
              'export fn sizes(xs: Array<string>) { xs |> transform((s) => s.length) |> transform((n) => n.missing) }')
    errors = open_doc(lsp, uri, source).errors
    assert any("missing" in e["message"] and "number" in e["message"] for e in errors), errors
    assert not open_doc(lsp, uri, source.replace("n.missing", "n + 1")).errors


@pytest.mark.parametrize("broken,repaired,target,message", [
    ("const value = (1 +)", "const value = (1 + 2)", ")", "expected expression"),
    ("const value = 1 +)", "const value = 1 + 2", ")", "expected expression"),
    ("fn f() { 1 +) }", "fn f() { 1 + 2 }", ")", "expected expression"),
    ('test "broken" { 1 +) }', 'test "broken" { 1 + 2 }', ")", "expected expression"),
    ("const value = match true { true }",
     "const value = match true { true -> 1, false -> 2 }", "}", "pattern -> expression"),
    ("const value = match true { true -> , false -> 2 }",
     "const value = match true { true -> 1, false -> 2 }", ",", "expected expression"),
    ('import { value } from "./missing_recovery_module"\nconst answer = value',
     "const answer = 1", '"./missing_recovery_module"', "cannot find module"),
    ('fn take(x: number): number { x }\nconst value = take("bad")',
     "fn take(x: number): number { x }\nconst value = take(1)", '"bad"', "expected"),
])
def test_incomplete_edit_diagnostics_and_repair(lsp, broken, repaired, target, message):
    source = broken + "\nconst intact = 42"
    result = open_doc(lsp, URI, source)
    error, = result.errors
    assert message in error["message"].lower(), error
    offset = source.rindex(target)
    line = source[:offset].count("\n")
    column = offset - (source.rfind("\n", 0, offset) + 1)
    assert error["range"]["start"]["line"] == line, error
    assert error["range"]["start"]["character"] <= column, error
    assert error["range"]["end"]["line"] == line, error
    assert error["range"]["end"]["character"] >= column + len(target), error
    lsp.send("textDocument/didChange", {
        "textDocument": {"uri": URI, "version": 2},
        "contentChanges": [{"text": repaired + "\nconst intact = 42"}],
    }, notification=True)
    publications = lsp.collect_notifications("textDocument/publishDiagnostics", timeout=10, uri=URI)
    assert publications, "Repair must publish diagnostics"
    assert not [d for d in publications[-1]["params"]["diagnostics"] if d.get("severity") == 1]


def test_interpolation_error_survives_independent_broken_statement(lsp):
    source = "const text = `${1 +}`\nconst broken = (1 +)"
    result = open_doc(lsp, URI, source)
    assert len(result.errors) == 2, result.errors
    assert [error["range"]["start"] for error in result.errors] == [
        {"line": 0, "character": source.index("}")},
        {"line": 1, "character": source.splitlines()[1].index(")")},
    ]
    assert all("expected expression" in error["message"] for error in result.errors)
    lsp.send("textDocument/didChange", {
        "textDocument": {"uri": URI, "version": 2},
        "contentChanges": [{"text": "const text = `${1 + 2}`\nconst broken = (1 + 2)"}],
    }, notification=True)
    publications = lsp.collect_notifications("textDocument/publishDiagnostics", timeout=10, uri=URI)
    assert publications
    assert not [d for d in publications[-1]["params"]["diagnostics"] if d.get("severity") == 1]


@pytest.mark.parametrize("source", ["const x = mock<User>(", "const x = mock<User>(]"])
def test_unfinished_mock_arguments_respond_and_recover(lsp, source):
    result = open_doc(lsp, URI, source)
    assert any("RightParen" in error["message"] for error in result.errors), result.errors
    for index, error in enumerate(result.errors):
        assert error not in result.errors[:index], result.errors
    lsp.send("textDocument/didChange", {
        "textDocument": {"uri": URI, "version": 2},
        "contentChanges": [{"text": "const x = 1"}],
    }, notification=True)
    publications = lsp.collect_notifications("textDocument/publishDiagnostics", timeout=10, uri=URI)
    assert publications
    assert not [d for d in publications[-1]["params"]["diagnostics"] if d.get("severity") == 1]

# ── Valid files: no errors expected ──────────────────────────────


VALID_SOURCES = [
    ("user Ok constructor", "enum Left { Ok(number, number), Missing, }\nexport fn pair(): Left { Ok(3, 5) }"),
    ("generic structural record", 'type Box<T> = { value: T }\nexport const box: Box<string> = { value: "ok" }'),
    ("contextual name in template", "const type = 5\nexport const text = `${type}`\n"),
    ("simple", F.SIMPLE),
    ("types + unions", F.TYPES),
    ("pipes", F.PIPES),
    ("Result/?", F.RESULT),
    ("for-block", F.FORBLOCK),
    ("nested match", F.NESTED_MATCH),
    ("multiple fns", F.MULTIPLE_FNS),
    ("tuple", F.TUPLE_FILE),
    ("option", F.OPTION_FILE),
    ("trait impl", F.TRAIT_FILE),
    ("spread type", F.SPREAD_FILE),
    ("record spread", F.RECORD_SPREAD),
    ("closure assign", F.CLOSURE_ASSIGN),
    ("nominal sum of string-like constructors", F.STRING_LITERAL_UNION_NATIVE),
    ("collect/error accumulation", F.COLLECT_FILE),
    ("default params", F.DEFAULT_PARAMS),
    ("when guards", F.WHEN_GUARD),
    ("large union (14 variants)", F.LARGE_UNION),
    ("inner const", F.INNER_CONST),
    ("todo/unreachable", F.TODO_UNREACHABLE),
    ("import for-block", F.IMPORT_FOR),
    ("closures", F.CLOSURE_FILE),
    ("dot shorthand", F.DOT_SHORTHAND),
    ("placeholder/partial app", F.PLACEHOLDER),
    ("range match", F.RANGE_MATCH),
    ("array patterns", F.ARRAY_PATTERN),
    ("string patterns", F.STRING_PATTERN),
    ("pipe into match", F.PIPE_INTO_MATCH),
    ("newtype wrappers", F.NEWTYPE_WRAPPER),
    ("newtypes", F.NEWTYPE),
    ("opaque types", F.OPAQUE_TYPE),
    ("tuple index access", F.TUPLE_INDEX),
    ("deriving", F.DERIVING),
    ("test blocks", F.TEST_BLOCK),
    ("unreachable", F.UNREACHABLE),
    ("map/set stdlib", F.MAP_SET),
    ("structural equality", F.STRUCTURAL_EQ),
    ("inline for", F.INLINE_FOR),
    ("number separators", F.NUMBER_SEPARATOR),
    ("multi-depth match", F.MULTI_DEPTH_MATCH),
    ("qualified variants", F.QUALIFIED_VARIANT),
    ("generic functions", F.GENERIC_FN),
    ("multiline pipe", F.MULTILINE_PIPE),
    ("use bind forms", F.USE_BIND),
    ("use as identifier", F.USE_AS_IDENT),
    ("reserved words as field names", F.RESERVED_WORD_FIELDS),
    ("comparator sort", F.SORT_WITH),
]


@pytest.mark.parametrize("name,source", VALID_SOURCES, ids=[s[0] for s in VALID_SOURCES])
def test_valid_file_no_errors(lsp, name, source):
    result = open_doc(lsp, URI, source)
    assert result.errors == [], f"Expected no errors for '{name}', got: {[e.get('message','') for e in result.errors]}"


def test_keywords_as_record_keys_and_jsx_props(lsp, tmp_path):
    root = Path(__file__).resolve().parents[2]
    (tmp_path / "node_modules").symlink_to(root / "node_modules", target_is_directory=True)
    result = open_doc(lsp, (tmp_path / "view.tg").as_uri(), F.TANGI_KEYWORD_PROPERTIES)
    assert not result.errors, result.errors


# ── Error detection ──────────────────────────────────────────────


def test_branching_generic_expansion_reports_complexity(lsp):
    nested = "number"
    for _ in range(25):
        nested = f"Pair<{nested}>"
    result = open_doc(lsp, URI, f"type Pair<T> = {{ left: T, right: T }}\nfn identity(value: {nested}): {nested} {{ value }}")
    assert any("structural complexity budget" in error["message"] and error["range"]["start"]["line"] == 1 for error in result.errors)


def test_generic_structural_record_checks_payload_and_scopes_parameter(lsp):
    source = 'type Box<T> = { value: T }\nconst bad: Box<number> = { value: "wrong" }\nconst leaked: T = 1'
    result = open_doc(lsp, URI, source)
    assert any("number" in error["message"] and '"wrong"' in error["message"] for error in result.errors)
    unknown = [error for error in result.errors if "unknown type `T`" in error["message"]]
    assert len(unknown) == 1
    assert unknown[0]["range"]["start"]["line"] == 2


def test_nested_interpolation_reports_the_original_line(lsp):
    result = open_doc(lsp, URI, "const text = `first\n${`nested ${1 +}`}`\n")
    assert result.errors
    for error in result.errors:
        start = error["range"]["start"]
        assert start["line"] == 1 and 12 <= start["character"] <= 15, error


@pytest.mark.parametrize("value", ["Some(None)", "Value(Clear)"])
def test_ambiguous_erased_payload(lsp, value):
    result = open_doc(lsp, URI, f"const x = {value}\n")
    assert any("cannot distinguish" in error["message"] for error in result.errors)


def test_banned_keywords_produce_errors(lsp):
    """var/class/enum should produce parse errors."""
    result = open_doc(lsp, URI, F.ERRORS_BANNED_KEYWORDS)
    assert len(result.errors) > 0, "Expected errors for banned keywords"


def test_reserved_word_binding_errors(lsp):
    """`const for = 1` should report one error that names the word."""
    result = open_doc(lsp, URI, F.RESERVED_WORD_BINDING)
    assert len(result.errors) == 1, f"Expected one error, got: {result.errors}"
    message = result.errors[0].get("message", "")
    assert "`for`" in message, f"Error should name the word, got: {message}"
    assert "JavaScript" in message, f"Error should name JavaScript, got: {message}"


def test_reserved_word_parameter_errors(lsp):
    """A parameter named `for` should report one error that names the word."""
    result = open_doc(lsp, URI, F.RESERVED_WORD_PARAMETER)
    assert len(result.errors) == 1, f"Expected one error, got: {result.errors}"
    assert "`for`" in result.errors[0].get("message", "")


def test_tangi_keyword_binding_errors(lsp):
    """`const match = 1` should report one error that names the word."""
    result = open_doc(lsp, URI, F.TANGI_KEYWORD_BINDING)
    assert len(result.errors) == 1, f"Expected one error, got: {result.errors}"
    message = result.errors[0].get("message", "")
    assert "`match`" in message, f"Error should name the word, got: {message}"
    assert "keyword in Tangi" in message, f"Error should say Tangi reserves it, got: {message}"


def test_named_partial_keeps_hole_types_in_source_order(lsp):
    source = """
fn pick(first: string, second: number, last: boolean): number { second }
const f = pick(last: _, second: 2, first: _)
const valid = f(true, "ok")
const invalid = f("wrong", false)
"""
    result = open_doc(lsp, URI, source)
    assert result.errors
    assert {e["range"]["start"]["line"] for e in result.errors} == {4}, result.errors


def test_bare_map_size_preserves_unknown_entry_types(lsp):
    source = """fn size(xs: Map): number { xs |> Map.size }
fn direct(xs: Map): number { Map.size(xs) }
fn narrow(xs: Map): Map<string, number> { xs }
"""
    result = open_doc(lsp, URI, source)
    assert [e["range"]["start"]["line"] for e in result.errors] == [2], result.errors
    assert "Map<string, number>" in result.errors[0]["message"]


def test_stdlib_pipe_extra_argument_errors(lsp):
    """`[3, 1, 2] |> Array.sort(cmp)` should report the wrong arity (#1492)."""
    result = open_doc(lsp, URI, F.STDLIB_PIPE_EXTRA_ARG)
    assert len(result.errors) > 0, "Expected an arity error"
    messages = " ".join(d.get("message", "") for d in result.errors)
    assert "expects 1 argument, found 2" in messages, (
        f"Expected an arity message, got: {messages}"
    )


def test_shadowing_detected(lsp):
    """Redeclaring a variable in the same scope should error."""
    result = open_doc(lsp, URI, F.SHADOWING)
    assert len(result.all) > 0, "Expected shadowing diagnostic"
    messages = " ".join(d.get("message", "").lower() for d in result.all)
    assert any(kw in messages for kw in ["already defined", "shadow", "redecl"]), (
        f"Expected shadowing message, got: {messages}"
    )


def test_undefined_variable(lsp):
    """Using an undefined variable should produce E002."""
    result = open_doc(lsp, URI, F.UNDEFINED_VAR)
    assert len(result.errors) > 0, "Expected undefined variable error"
    messages = " ".join(d.get("message", "").lower() for d in result.errors)
    assert any(kw in messages for kw in ["undefined", "not defined", "undeclared"]), (
        f"Expected undefined variable message, got: {messages}"
    )


def test_deep_input_is_diagnosed_and_next_edit_recovers(lsp):
    result = open_doc(lsp, URI, "const x = " + "(" * 2000 + "1" + ")" * 2000)
    error, = result.errors
    assert "nesting limit" in error["message"]
    assert not open_doc(lsp, URI, F.SIMPLE).errors



def test_type_mismatch(lsp):
    """Assigning number to string should produce E001."""
    result = open_doc(lsp, URI, F.TYPE_MISMATCH)
    assert "E001" in result.codes, f"Expected E001, got codes: {result.codes}"


@pytest.mark.parametrize("source, code, target", [
    ('fn bad(): Array<number> { [1, 2] |> Array.take("two") }', "E001", '"two"'),
    ("type Tree = Array<Tree>", "E001", "Array<Tree>"),
    ("const _read = ({ error }) => error.message", "E025", "message"),
    ("enum Tree { Leaf, λ, }", "E028", "λ"),
    ("type Handler = (number) -> number\nfn bad(x: unknown): Result<Handler, Error> { parse<Handler>(x) }", "E058", "Handler"),
])
def test_invalid_contract_points_at_the_offending_type_or_value(lsp, source, code, target):
    result = open_doc(lsp, URI, source)
    error, = result.errors
    assert error["code"] == code
    line = source.count("\n")
    start = source.splitlines()[line].rindex(target)
    assert error["range"] == {
        "start": {"line": line, "character": start},
        "end": {"line": line, "character": start + len(target)},
    }


def test_bare_string_literal_union(lsp):
    result = open_doc(lsp, URI, F.STRING_LITERAL_UNION)
    assert not result.errors, result.errors


def test_bare_use_without_arrow_errors(lsp):
    """`use` without `<-` falls through to identifier lookup and errors (#1200)."""
    result = open_doc(lsp, URI, F.USE_BARE)
    assert len(result.errors) > 0, "Expected an error for bare `use` without <-"


# ── Exhaustiveness checking (E004) ──────────────────────────────


@pytest.mark.parametrize(
    "name,source",
    [
        ("union missing variants", F.MATCH_EXHAUSTIVE),
        ("partial match Color", F.PARTIAL_MATCH),
        ("number without wildcard", F.MATCH_NUMBER_NO_WILDCARD),
        ("string without wildcard", F.MATCH_STRING_NO_WILDCARD),
        ("number guards without wildcard", F.MATCH_NUMBER_GUARDS_NO_WILDCARD),
        ("ranges without wildcard", F.MATCH_RANGES_NO_WILDCARD),
        ("tuple missing cases", F.MATCH_TUPLE_MISSING),
    ],
)
def test_non_exhaustive_match(lsp, name, source):
    """Non-exhaustive matches should produce E004."""
    result = open_doc(lsp, URI, source)
    assert "E004" in result.codes, (
        f"Expected E004 for '{name}', got codes: {result.codes}, "
        f"messages: {[d.get('message','') for d in result.all]}"
    )


# ── Qualified/ambiguous variants ─────────────────────────────────


def test_ambiguous_variant_with_qualification_ok(lsp):
    """Qualified + unambiguous bare variants should have no errors."""
    result = open_doc(lsp, URI, F.AMBIGUOUS_VARIANT)
    assert result.errors == [], f"Expected no errors, got: {[e.get('message','') for e in result.errors]}"


def test_bare_ambiguous_variant_errors(lsp):
    """Using a bare ambiguous variant should error."""
    source = 'enum Color { Red, Green, Blue, }\nenum Light { Red, Yellow, Green }\nconst _x = Red\n'
    result = open_doc(lsp, URI, source)
    messages = " ".join(e.get("message", "").lower() for e in result.errors)
    assert "ambiguous" in messages, f"Expected ambiguous error, got: {[e.get('message','') for e in result.errors]}"


# ── Generic functions ────────────────────────────────────────────


def test_generic_fn_no_type_mismatch(lsp):
    """Generic functions should not produce E001 type mismatch errors."""
    result = open_doc(lsp, URI, F.GENERIC_FN)
    type_errs = [c for c in result.codes if c == "E001"]
    assert type_errs == [], f"Expected no E001 errors for generics, got: {[e.get('message','') for e in result.errors]}"
