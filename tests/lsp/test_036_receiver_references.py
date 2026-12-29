"""Task 18: method identity follows its receiver, never its spelling alone."""

import pytest

from .conftest import URI, def_locations, open_doc, result_list
from .test_code_actions import apply_action
from .test_rename import lsp


SOURCE = """struct User { name: string }
impl User {
    fn greet(self): string { self.name }
}
struct Company { name: string }
impl Company {
    fn greet(self): string { self.name }
}
const user = User { name: "Ada" }
const company = Company { name: "Tangi" }
const a = user.greet()
const b = User.greet(user)
const c = user |> greet
const unbound = User.greet
const d = company.greet()
const local = {
fn greet(value: number): number { value }
const free = greet(42)
free
}
"""


def test_receiver_references_and_rename(lsp):
    open_doc(lsp, URI, SOURCE)
    locations = result_list(lsp.references(URI, 2, 8))
    assert {location["range"]["start"]["line"] for location in locations} == {2, 10, 11, 12, 13}
    response = lsp.rename(URI, 2, 8, "salute")
    assert "error" not in response, response
    fixed = apply_action(SOURCE, URI, {"edit": response["result"]})
    assert "user.salute()" in fixed and "User.salute(user)" in fixed
    assert "user |> salute" in fixed and "const unbound = User.salute" in fixed
    assert "company.greet()" in fixed and "fn greet(value:" in fixed and "free = greet(42)" in fixed
    assert not open_doc(lsp, URI, fixed).errors


def test_imported_receiver_references(lsp, tmp_path):
    (tmp_path / "package.json").write_text("{}")
    module = tmp_path / "user.tg"
    module.write_text('export struct User { name: string }\nexport impl User { fn greet(self): string { self.name } }\n')
    uri = (tmp_path / "main.tg").as_uri()
    source = 'import { User } from "./user"\nconst user = User { name: "Ada" }\nconst a = user.greet()\nconst b = User.greet(user)\nconst c = user |> greet\n'
    open_doc(lsp, module.as_uri(), module.read_text())
    open_doc(lsp, uri, source)
    locations = result_list(lsp.references(uri, 2, 16))
    assert {(item["uri"], item["range"]["start"]["line"]) for item in locations} == {
        (module.as_uri(), 1), (uri, 2), (uri, 3), (uri, 4),
    }


@pytest.mark.parametrize('name', ['User', 'Customer'])
def test_barrel_method_navigation_and_rename(lsp, tmp_path, name):
    owner = tmp_path / 'user.tg'
    owner.write_text('export struct User { name: string }\nexport impl User { fn greet(self): string { self.name } }\n')
    exported = 'User' if name == 'User' else f'User as {name}'
    (tmp_path / 'barrel.tg').write_text(f'export {{ {exported} }} from "./user"')
    (tmp_path / 'index.tg').write_text(f'export {{ {name} }} from "./barrel"')
    uri = (tmp_path / 'main.tg').as_uri()
    source = f'import {{ {name} }} from "./index"\nconst user = {name} {{ name: "Ada" }}\nconst a = user.greet()\n'
    open_doc(lsp, owner.as_uri(), owner.read_text())
    assert not open_doc(lsp, uri, source).errors
    locations = def_locations(lsp.goto_definition(uri, 2, 16))
    assert locations and locations[0]['uri'] == owner.as_uri(), locations
    rename = lsp.rename(owner.as_uri(), 1, 23, 'salute')
    assert 'user.salute()' in apply_action(source, uri, {'edit': rename['result']})



def test_record_property_is_not_reinterpreted_as_method(lsp):
    source = 'struct User { name: string }\nconst user = User { name: "Ada" }\nconst value = user.name\n'
    assert not open_doc(lsp, URI, source).errors
    response = lsp.rename(URI, 0, 15, "label")
    # Unsupported field renames must be refused, never partially applied.
    if response.get("result") is not None:
        fixed = apply_action(source, URI, {"edit": response["result"]})
        assert 'User { label:' in fixed and 'user.label' in fixed, fixed
        assert not open_doc(lsp, URI, fixed).errors


def test_method_rename_rejects_pipe_binding_capture(lsp):
    source = '''struct User { name: string }
impl User { fn greet(self): string { self.name } }
fn run(user: User, salute: (User) -> string): string { user |> greet }
'''
    assert not open_doc(lsp, URI, source).errors
    response = lsp.rename(URI, 1, 16, "salute")
    assert response.get("error"), response


def test_template_interpolation_method_references_and_rename(lsp):
    source = '''struct User { name: string }
impl User { fn greet(self): string { self.name } }
const user = User { name: "Ada" }
const message = `${user.greet()}`
'''
    assert not open_doc(lsp, URI, source).errors
    locations = result_list(lsp.references(URI, 1, 16))
    assert {item["range"]["start"]["line"] for item in locations} == {1, 3}, locations
    response = lsp.rename(URI, 1, 16, "salute")
    assert "error" not in response, response
    fixed = apply_action(source, URI, {"edit": response["result"]})
    assert '${user.salute()}' in fixed, fixed
    assert not open_doc(lsp, URI, fixed).errors


def test_imported_methods_with_equal_source_spans_keep_identity(lsp, tmp_path):
    (tmp_path / "package.json").write_text("{}")
    for owner in ("User", "Team"):
        module = tmp_path / f"{owner.lower()}.tg"
        module.write_text(f'export struct {owner} {{ name: string }}\nexport impl {owner} {{ fn greet(self): string {{ self.name }} }}\n')
        open_doc(lsp, module.as_uri(), module.read_text())
    uri = (tmp_path / "main.tg").as_uri()
    source = '''import { User } from "./user"
import { Team } from "./team"
const user = User { name: "Ada" }
const team = Team { name: "Tangi" }
const a = user.greet()
const b = team.greet()
'''
    assert not open_doc(lsp, uri, source).errors
    locations = result_list(lsp.references(uri, 5, 16))
    assert {(item["uri"], item["range"]["start"]["line"]) for item in locations} == {
        ((tmp_path / "team.tg").as_uri(), 1), (uri, 5),
    }, locations
    response = lsp.rename(uri, 5, 16, "salute")
    assert "error" not in response, response
    fixed = apply_action(source, uri, {"edit": response["result"]})
    assert "team.salute()" in fixed and "user.greet()" in fixed, fixed
    assert (tmp_path / "user.tg").as_uri() not in response["result"]["changes"]
    team = tmp_path / "team.tg"
    fixed_team = apply_action(team.read_text(), team.as_uri(), {"edit": response["result"]})
    assert "fn salute(" in fixed_team, fixed_team
    open_doc(lsp, team.as_uri(), fixed_team)
    assert not open_doc(lsp, uri, fixed).errors


def test_internal_declaration_rename_reaches_same_package_import(lsp, tmp_path):
    (tmp_path / "package.json").write_text("{}")
    module = tmp_path / "secret.tg"
    module.write_text("internal fn secret(): number { 1 }\n")
    uri = (tmp_path / "main.tg").as_uri()
    source = 'import { secret } from "./secret"\nconst value = secret()\n'
    open_doc(lsp, module.as_uri(), module.read_text())
    assert not open_doc(lsp, uri, source).errors
    locations = result_list(lsp.references(module.as_uri(), 0, 14))
    assert {(item["uri"], item["range"]["start"]["line"]) for item in locations} == {
        (module.as_uri(), 0), (uri, 0), (uri, 1),
    }, locations
    response = lsp.rename(module.as_uri(), 0, 14, "renamed")
    assert "error" not in response, response
    fixed = apply_action(source, uri, {"edit": response["result"]})
    assert 'import { renamed }' in fixed and 'value = renamed()' in fixed, fixed
    fixed_module = apply_action(module.read_text(), module.as_uri(), {"edit": response["result"]})
    assert "internal fn renamed(" in fixed_module, fixed_module
    open_doc(lsp, module.as_uri(), fixed_module)
    assert not open_doc(lsp, uri, fixed).errors
