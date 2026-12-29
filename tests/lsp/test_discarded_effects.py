"""Promise discards warn; unhandled Results preserve their existing error."""

from .conftest import URI, at, open_doc


PRELUDE = """async fn save(): Result<number, string> { Ok(1) }
fn validate(): Result<number, string> { Ok(1) }
"""


def test_discarded_promise_warns_and_unhandled_result_errors(lsp):
    source = PRELUDE + """export async fn confirm(): number {
    save()
    save().await
    validate()
    0
}
"""
    result = open_doc(lsp, URI, source)
    effects = [d for d in result.all if d.get("code") in ("W009", "E006")]
    assert [d["code"] for d in effects] == ["W009", "E006", "E006"], result.all
    assert [d["severity"] for d in effects] == [2, 1, 1], effects
    assert len(result.errors) == 2, result.all
    for diagnostic, needle in zip(effects, ["    save()", "    save().await", "    validate()"]):
        line, _ = at(source, needle)
        assert diagnostic["range"]["start"] == {"line": line, "character": 4}
        assert diagnostic["range"]["end"]["line"] == line


def test_returned_handled_and_explicit_discards_are_quiet(lsp):
    source = PRELUDE + """export fn returned() { save() }
export fn returnedResult() { validate() }
export async fn confirm(): Result<number, string> {
    const value = save().await?
    Ok(value)
}
export fn checkout(): number {
    const _ignored = validate()
    match validate() { Ok(value) -> value, Err(_) -> 0 }
}
export fn background(): number {
    const _ignored = save()
    0
}
"""
    result = open_doc(lsp, URI, source)
    assert not result.errors, result.all
    assert not ({"W009", "E006"} & set(result.codes)), result.all
