"""Task 19: actionable method migration without changing lexical calls."""

from .conftest import URI, open_doc
from .test_code_actions import actions_for, apply_action


DECL = 'struct User { name: string }\nimpl User { fn greet(self): string { self.name } }\nconst user = User { name: "Ada" }\n'


def test_unresolved_receiver_call_has_rechecking_fix(lsp):
    source = DECL + 'const value = greet(user)\n'
    diagnostics = open_doc(lsp, URI, source).all
    diagnostic = next(item for item in diagnostics if '`greet` is not defined' in item['message'])
    actions = actions_for(lsp, URI, diagnostic)
    action = next(item for item in actions if item['title'].startswith('Use `user.greet('))
    fixed = apply_action(source, URI, action)
    assert 'const value = user.greet()' in fixed
    assert not open_doc(lsp, URI, fixed).errors


def test_shadowing_function_does_not_get_method_fix(lsp):
    source = DECL + 'fn greet(value: number): number { value }\nconst value = greet(user)\n'
    diagnostics = open_doc(lsp, URI, source).all
    for diagnostic in diagnostics:
        assert not any(item['title'].startswith('Use `user.greet(') for item in actions_for(lsp, URI, diagnostic))


def test_legacy_record_default_has_struct_fix(lsp):
    source = 'type User = { name: string = "Ada" }\n'
    diagnostics = open_doc(lsp, URI, source).all
    diagnostic = next(item for item in diagnostics if 'struct' in item['message'])
    actions = actions_for(lsp, URI, diagnostic)
    action = next(item for item in actions if item['title'] == 'Replace nominal declaration with `struct`')
    fixed = apply_action(source, URI, action)
    assert fixed.startswith('struct User {')
    assert not open_doc(lsp, URI, fixed).errors
