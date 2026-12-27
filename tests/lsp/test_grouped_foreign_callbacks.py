from .conftest import open_and_diagnose


DECLARATION = '''export function select<T, U>(options: {
  query: () => T; select: (value: T) => U
}): U { return options.select(options.query()); }
'''

SOURCE = '''import trusted { select } from "./foreign"
export fn nameLength(): number {
  select({ query: () => ({ id: 7, name: "Ada" }), select: (person) => person.name.length })
}
'''


def test_grouped_generic_callback_producer_infers_editor_input_and_result(lsp, tmp_path):
    (tmp_path / "package.json").write_text('{"name":"grouped-foreign-callbacks"}')
    (tmp_path / "foreign.ts").write_text(DECLARATION)
    result = open_and_diagnose(lsp, (tmp_path / "main.fl").as_uri(), SOURCE)
    assert not result.errors, result.errors


def test_grouped_generic_callback_producer_rejects_bad_editor_field(lsp, tmp_path):
    (tmp_path / "package.json").write_text('{"name":"grouped-foreign-callbacks-invalid"}')
    (tmp_path / "foreign.ts").write_text(DECLARATION)
    source = SOURCE.replace("person.name.length", "person.missing")
    result = open_and_diagnose(lsp, (tmp_path / "main.fl").as_uri(), source)
    assert any("missing" in error["message"] for error in result.errors), result.errors
    assert "E051" not in result.codes
