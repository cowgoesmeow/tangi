"""Task 21: inferred method results remain concrete in editor queries."""

from .conftest import URI, at, hover_text, open_doc


DECL = '''struct Box<T> { value: T }
impl Box<T> {
    fn get(self): T { self.value }
    fn map<U>(self, f: (T) -> U): Box<U> { Box { value: f(self.value) } }
}
'''


def test_chained_generic_results_are_substituted(lsp):
    source = DECL + '''const box = Box { value: 42 }
const mapped = box.map((value) => value + 1)
const result = mapped.get()
const useResult = result + 1
'''
    assert not open_doc(lsp, URI, source).errors
    mapped = hover_text(lsp.hover(URI, *at(source, 'mapped =')))
    result = hover_text(lsp.hover(URI, *at(source, 'result =')))
    assert 'Box<number>' in mapped and 'unknown' not in mapped, mapped
    assert 'number' in result and 'unknown' not in result, result


def test_generic_argument_mismatch_identifies_argument(lsp):
    source = DECL + '''const box = Box { value: 42 }
const invalid = box.map((value: string) => value)
'''
    errors = open_doc(lsp, URI, source).errors
    mismatch = next(item for item in errors if 'string' in item['message'] and 'number' in item['message'])
    assert mismatch['range']['start']['line'] == 6, mismatch
    assert mismatch['range']['start']['character'] >= len('const invalid = box.map('), mismatch
