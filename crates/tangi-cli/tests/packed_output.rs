#[path = "fixtures/packed_monorepo/harness.rs"]
mod harness;

#[test]
fn generated_output_exposes_plain_typescript_struct_and_enum_apis() {
    harness::verify_packed_domain(
        "export {};",
        r#"
export struct User { name: string }
export impl User {
    fn new(name: string): User { User { name } }
    fn greeting(self): string { `Hello, ${self.name}` }
}
export enum Status { Pending, Failed(string) }
export impl Status {
    fn isTerminal(self): boolean {
        match self { Pending -> false, Failed(_) -> true }
    }
}
"#,
        r#"
import { User, Status } from '@app/domain';
const user: User = User.new('Ada');
const greeting: string = User.greeting(user);
const status: Status = Status.Failed('Payment declined');
const terminal: boolean = Status.isTerminal(status);
if (greeting !== 'Hello, Ada' || !terminal) throw Error('plain TypeScript API');
if (Status.isTerminal({ __tag: 'Pending' })) throw Error('nullary enum API');
if (false) {
  // @ts-expect-error constructor parameters retain their declared type
  User.new(42);
  // @ts-expect-error method receivers retain their fields
  User.greeting({ name: 42 });
  // @ts-expect-error enum constructor payloads retain their declared type
  Status.Failed(42);
  // @ts-expect-error result types must not become any
  const wrong: number = User.greeting(user);
}
"#,
    );
}

#[test]
fn emitted_typescript_is_a_strict_consumer_input_without_declaration_shortcuts() {
    let root = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
    harness::package(root.path(), "@app/domain", true);
    std::fs::write(
        root.path().join("src/index.tg"),
        r#"
export struct Box<T> { value: T }
export impl Box<T> {
    fn new(value: T): Box<T> { Box { value } }
    fn map<U>(self, f: (T) -> U): Box<U> { Box { value: f(self.value) } }
    async fn get(self): T { self.value }
    async fn pick(self, flag: boolean = false, value: T): T { if flag { self.value } else { value } }
}
export enum Cell<T> { CellValue(T) }
export fn makeCell() {
    const make = Cell.CellValue
    make
}
"#,
    )
    .unwrap();
    harness::ok(harness::tangi(
        root.path(),
        &[
            "build",
            "src",
            "--emit",
            "ts",
            "--root-dir",
            "src",
            "--out-dir",
            "generated",
        ],
    ));
    std::fs::write(
        root.path().join("consumer.ts"),
        r#"
import { Box } from './generated/index.js';
import { makeCell, type Cell } from './generated/index.js';
const adopted: Promise<number> = Box.get(Box.new(Promise.resolve(42)));
const chosen: Promise<number> = Box.pick(Box.new(1), undefined, 2);
if (false) {
  // @ts-expect-error a later required parameter cannot disappear
  Box.pick(Box.new(1), true);
}
const make = makeCell();
const numeric: Cell<number> = make(42);
const text: Cell<string> = make('text');
const value: Box<number> = Box.map(Box.new('Ada'), name => name.length);
if (value.value !== 3) throw Error('generated TypeScript method ABI');
if (false) {
  // @ts-expect-error the emitted TypeScript must preserve generic callback inputs
  Box.map(Box.new('Ada'), (name: number) => name + 1);
}
"#,
    )
    .unwrap();
    harness::tsc(root.path(), "consumer.ts", false);
    harness::run(root.path());
}
