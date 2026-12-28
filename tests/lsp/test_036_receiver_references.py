"""Task 18: method identity follows its receiver, never its spelling alone."""

from .conftest import URI, open_doc, result_list
from .test_code_actions import apply_action


SOURCE = """struct User { name: string }
impl User {
    fn greet(self): string { self.name }
}
struct Company { name: string }
impl Company {
    fn greet(self): string { self.name }
}
const user = User { name: "Ada" }
const company = Company { name: "Floe" }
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
    module = tmp_path / "user.fl"
    module.write_text('export struct User { name: string }\nexport impl User { fn greet(self): string { self.name } }\n')
    uri = (tmp_path / "main.fl").as_uri()
    source = 'import { User } from "./user"\nconst user = User { name: "Ada" }\nconst a = user.greet()\nconst b = User.greet(user)\nconst c = user |> greet\n'
    open_doc(lsp, module.as_uri(), module.read_text())
    open_doc(lsp, uri, source)
    locations = result_list(lsp.references(uri, 2, 16))
    assert {(item["uri"], item["range"]["start"]["line"]) for item in locations} == {
        (module.as_uri(), 1), (uri, 2), (uri, 3), (uri, 4),
    }
