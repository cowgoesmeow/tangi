from .conftest import open_and_diagnose


DECLARATION = '''export function select<T, U>(options: {
  query?: ((context: { meta: Record<string, unknown> }) => T) | symbol;
  select?: (value: T) => U;
}): U {
  if (typeof options.query !== 'function' || !options.select) throw Error('missing callback');
  return options.select(options.query({ meta: {} }));
}
'''

SOURCE = '''import trusted { select } from "./foreign"
export fn nextId(): number {
  select({ query: () => ({ id: 7, name: "Ada" }), select: (person) => person.id + 1 })
}
'''


def test_grouped_generic_callback_producer_infers_editor_input_and_result(lsp, tmp_path):
    (tmp_path / "package.json").write_text('{"name":"grouped-foreign-callbacks"}')
    (tmp_path / "foreign.ts").write_text(DECLARATION)
    result = open_and_diagnose(lsp, (tmp_path / "main.tg").as_uri(), SOURCE)
    assert not result.errors, result.errors


def test_grouped_generic_callback_producer_rejects_bad_editor_field(lsp, tmp_path):
    (tmp_path / "package.json").write_text('{"name":"grouped-foreign-callbacks-invalid"}')
    (tmp_path / "foreign.ts").write_text(DECLARATION)
    source = SOURCE.replace("person.id + 1", "person.missing")
    result = open_and_diagnose(lsp, (tmp_path / "main.tg").as_uri(), source)
    assert any("missing" in error["message"] for error in result.errors), result.errors
    assert "E051" not in result.codes
