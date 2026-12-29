"""Typed pipeline/propagation hints use current buffers and UTF-16 positions."""

from .conftest import hover_text, open_doc


def hints(lsp, uri, start=None, end=None):
    request = lsp.send('textDocument/inlayHint', {
        'textDocument': {'uri': uri},
        'range': {'start': start or {'line': 0, 'character': 0},
                  'end': end or {'line': 100, 'character': 0}},
    })
    response = lsp.wait_response(request)
    assert 'error' not in response, response
    return response['result'] or []


def utf16(text):
    return len(text.encode('utf-16-le')) // 2


def test_pipeline_intermediates_and_utf16(lsp, tmp_path):
    uri = (tmp_path / 'pipeline.tg').as_uri()
    line = 'const answer = "😀" |> size |> render'
    text = ('fn size(value: string): number { 1 }\n'
            'fn render(value: number): string { "ok" }\n' + line)
    open_doc(lsp, uri, text)
    result = hints(lsp, uri)
    expected = [
        ({'line': 2, 'character': utf16(line[:line.index(' |>')])}, ': string'),
        ({'line': 2, 'character': utf16(line[:line.rindex(' |>')])}, ': number'),
    ]
    assert [(item['position'], item['label']) for item in result] == expected
    selected = hints(lsp, uri, expected[1][0], expected[1][0])
    assert [(item['position'], item['label']) for item in selected] == [expected[1]]
    for operator in (line.index('|>'), line.rindex('|>')):
        response = lsp.hover(uri, 2, utf16(line[:operator]))
        assert 'first argument' in hover_text(response)
        assert response['result']['range']['start']['character'] == utf16(line[:operator])


def test_question_propagation_hover_and_current_buffer(lsp, tmp_path):
    uri = (tmp_path / 'propagation.tg').as_uri()
    text = ('fn run(value: Result<number, string>): Result<number, string> {\n'
            '    const result = value?\n    Ok(result)\n}')
    open_doc(lsp, uri, text)
    result = hints(lsp, uri)
    assert [(item['position'], item['label']) for item in result] == [
        ({'line': 1, 'character': 25}, ': number')]
    hover = hover_text(lsp.hover(uri, 1, 24))
    assert 'Ok' in hover and 'Err' in hover and '`string`' in hover
    updated = ('fn run(value: Option<string>): Option<string> {\n'
               '    const result = value?\n    Some(result)\n}')
    lsp.send('textDocument/didChange', {
        'textDocument': {'uri': uri, 'version': 2},
        'contentChanges': [{'text': updated}],
    }, notification=True)
    assert [item['label'] for item in hints(lsp, uri)] == [': string']
    hover = hover_text(lsp.hover(uri, 1, 24))
    assert 'Some' in hover and 'None' in hover and 'Err' not in hover


def test_no_operator_hints_for_comments_strings_or_unknowns(lsp, tmp_path):
    uri = (tmp_path / 'no-hints.tg').as_uri()
    open_doc(lsp, uri, 'const text = "|> ?"\n// missing |> call?\nconst bad = missing |> absent')
    assert hints(lsp, uri) == []
    assert not hover_text(lsp.hover(uri, 0, 14))


def test_pipe_generic_function_accepts_concrete_receiver(lsp, tmp_path):
    uri = (tmp_path / 'generic.tg').as_uri()
    text = 'fn identity<T>(value: T): T { value }\nconst result = 42 |> ident'
    open_doc(lsp, uri, text)
    response = lsp.completion(uri, 1, len(text.splitlines()[1]))['result']
    items = response if isinstance(response, list) else response['items']
    identity = next(item for item in items if item['label'] == 'identity')
    assert identity.get('sortText', '').startswith('0'), identity
