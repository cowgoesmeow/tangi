"""Task 22: shared LSP behavior for enum methods and package visibility."""

from .conftest import URI, at, completion_labels, def_locations, hover_text, open_doc


def test_enum_methods_and_first_class_references(lsp):
    source = '''enum State { Ready, Waiting(number) }
impl State {
    fn ready(self): boolean { match self { State.Ready -> true, State.Waiting(_) -> false } }
    fn initial(): State { State.Ready }
}
const state = State.initial()
const check = State.ready
const result = check(state)
const direct = state.ready()
'''
    assert not open_doc(lsp, URI, source).errors
    location = def_locations(lsp.goto_definition(URI, *at(source, 'ready()')))
    assert location and location[0]['range']['start']['line'] == 2, location
    assert 'boolean' in hover_text(lsp.hover(URI, *at(source, 'result =')))
    source += 'state.'
    open_doc(lsp, URI, source)
    labels = completion_labels(lsp.completion(URI, 9, 6))
    assert 'ready' in labels and 'initial' not in labels, labels


def test_internal_autoimports_stay_in_package(lsp, tmp_path):
    (tmp_path / 'package.json').write_text('{}')
    module = tmp_path / 'shared.tg'
    module.write_text('internal fn secret(): number { 1 }\nexport fn publicValue(): number { 2 }\n')
    open_doc(lsp, module.as_uri(), module.read_text())
    uri = (tmp_path / 'main.tg').as_uri()
    open_doc(lsp, uri, 'sec')
    assert 'secret' in completion_labels(lsp.completion(uri, 0, 3))
    nested = tmp_path / 'nested'
    nested.mkdir()
    (nested / 'package.json').write_text('{}')
    outside = (nested / 'main.tg').as_uri()
    open_doc(lsp, outside, 'sec')
    assert 'secret' not in completion_labels(lsp.completion(outside, 0, 3))


def test_internal_imported_methods_are_hidden_across_packages(lsp, tmp_path):
    (tmp_path / 'package.json').write_text('{}')
    module = tmp_path / 'user.tg'
    module.write_text('export struct User { name: string }\nexport impl User { internal fn secret(self): string { self.name }\nfn publicName(self): string { self.name } }\n')
    nested = tmp_path / 'nested'
    nested.mkdir()
    (nested / 'package.json').write_text('{}')
    uri = (nested / 'main.tg').as_uri()
    source = 'import { User } from "../user"\nconst user = User { name: "Ada" }\nuser.'
    open_doc(lsp, uri, source)
    labels = completion_labels(lsp.completion(uri, 2, 5))
    assert 'publicName' in labels and 'secret' not in labels, labels


def test_imported_enum_method_completion_retains_scoped_owner(lsp, tmp_path):
    module = tmp_path / 'state.tg'
    module.write_text('''export enum State { Ready, Waiting(number) }
export impl State {
    fn ready(self): boolean { match self { State.Ready -> true, State.Waiting(_) -> false } }
    fn initial(): State { State.Ready }
}
''')
    uri = (tmp_path / 'main.tg').as_uri()
    source = 'import { State } from "./state"\nconst state = State.initial()\nconst result = state.ready()\n'
    assert not open_doc(lsp, uri, source).errors
    open_doc(lsp, uri, source + 'state.')
    labels = completion_labels(lsp.completion(uri, 3, 6))
    assert 'ready' in labels and 'initial' not in labels, labels
