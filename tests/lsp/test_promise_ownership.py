from .conftest import at, hover_text, open_doc


def test_r1_promise_rejection_method_is_not_payload_access(lsp, tmp_path):
    uri = (tmp_path / "promise_methods.tg").as_uri()
    source = '''export fn rejection(value: Promise<number>): Promise<number> {
    value.catch((_error) => 0)
}
export fn cleaned(value: Promise<number>, cleanup: () -> ()): Promise<number> {
    value.finally(cleanup)
}
'''
    result = open_doc(lsp, uri, source)
    assert not result.errors, result.all
    assert "E026" not in result.codes, result.all
    hover = hover_text(lsp.hover(uri, *at(source, "value.catch", offset=len("value."))))
    assert "Promise" in hover, hover


def test_explicit_ownership_and_default_warnings(lsp, tmp_path):
    uri = (tmp_path / "promise_owners.tg").as_uri()
    source = '''async fn save(): number { 1 }
fn accepts(callback: () -> ()): () { callback() }
export fn floating(): () {
    save()
    ()
}
export fn callback(): () { accepts(save) }
export fn ignored(): () { Promise.ignore(save()) }
export fn detached(): () { Promise.detach(save(), (_error) => ()) }
'''
    result = open_doc(lsp, uri, source)
    assert not result.errors, result.all
    ownership = [diagnostic for diagnostic in result.all if diagnostic.get("code") in ("W009", "W014")]
    assert {diagnostic["code"] for diagnostic in ownership} == {"W009", "W014"}, result.all
    assert all(diagnostic["severity"] == 2 for diagnostic in ownership)
    expected_lines = {at(source, "    save()")[0], at(source, "accepts(save)")[0]}
    assert {diagnostic["range"]["start"]["line"] for diagnostic in ownership} == expected_lines, ownership


def test_optional_call_hover_preserves_absence_and_bad_members_are_errors(lsp, tmp_path):
    uri = (tmp_path / "optional_calls.tg").as_uri()
    source = '''type Present = { present: number }
export fn invoke(operation: Option<(number) -> number>): Option<number> {
    const result = operation?.(2)
    result
}
export fn missing(receiver: Option<Present>) { receiver?.absent }
'''
    result = open_doc(lsp, uri, source)
    assert len(result.errors) == 1, result.all
    assert result.errors[0]["range"]["start"]["line"] == at(source, "receiver?.absent")[0], result.all
    hover = hover_text(lsp.hover(uri, *at(source, "    result", offset=4)))
    assert "number" in hover and ("Option" in hover or "undefined" in hover), hover


def test_optional_void_and_throwing_rejection_handler_keep_their_contract(lsp, tmp_path):
    uri = (tmp_path / "promise_void_and_never.tg").as_uri()
    source = '''export fn send(handler: Option<(unknown) -> ()>, error: unknown): () {
    handler?.(error)
}
export fn recover(action: () -> (), handler: Option<(unknown) -> ()>): () {
    try { action() } catch (error) { handler?.(error) }
}
export fn rethrow<T>(value: Promise<T>): Promise<T> {
    value.catch((error) => { throw error })
}
'''
    result = open_doc(lsp, uri, source)
    assert not result.errors, result.all
