use std::{fs, process::Command};

#[test]
fn imported_patch_and_comparison_preserve_values_and_references() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    fs::create_dir(dir.join("src")).unwrap();
    fs::write(
        dir.join("src/types.tg"),
        r#"
#[derive(Eq, Patch)]
export struct Preferences { notify: boolean = true, limit: number = 4 }
#[derive(Eq, Patch)]
#[patch(skip: [id], nested: [prefs])]
export struct User { id: string, name: string, prefs: Preferences, note: Option<string> }
#[derive(Patch)]
export struct Button { action: () -> number }
export struct Key { id: number, label: string }
export struct Profile { readonly id: number, name: string, readonly note: Option<string> }
impl Eq for Key {
    fn eq(self, other: Key): boolean { self.id == other.id }
}
#[derive(Eq)]
export enum Status { Ready, Waiting(number) }
type Maybe = Option<string>
#[derive(Eq, Patch)]
export struct Row { constructor: string, text: Maybe, status: Result<number, string> }
#[opaque]
#[derive(Eq)]
export struct Secret { n: number }
export fn secret(n: number): Secret { Secret { n } }
#[opaque]
#[derive(Eq)]
export enum Hidden { Present(number), Missing }
export fn hidden(n: number): Hidden { Present(n) }
"#,
    )
    .unwrap();
    fs::write(
        dir.join("src/edit.tg"),
        r#"
import { User, Key, Status } from "./types"
export fn compare(a: User, b: User): boolean { a.eq(b) && User.eq(a, b) && (a |> User.eq(b)) }
export fn changes(a: User, b: User): User.Changes { a.diff(b) }
export fn apply(a: User, delta: User.Mutation): User { a.patch(delta) }
export fn clear(a: User): User { a.patch({ note: None }) }
export fn equivalent(a: Key, b: Key): boolean {
    a.eq(b) && Key.eq(a, b) && (a |> Key.eq(b)) && Array.eq([a], [b]) && a != b
}
export fn statuses(): boolean { Waiting(1).eq(Waiting(1)) && !Ready.eq(Waiting(2)) }
export fn sameQueue(a: Array<Status>): boolean { a.eq([Ready, Waiting(1)]) }
"#,
    )
    .unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_tangi"))
        .current_dir(dir)
        .args(["build", "src"])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
    fs::write(dir.join("test.ts"), r#"
import { User, Preferences, Button } from './.tangi/src/types';
import { compare, apply, changes, clear, equivalent, statuses, sameQueue } from './.tangi/src/edit';
import { Key, Profile } from './.tangi/src/types';
const profile: Profile = Profile({id: 7, name: 'first'});
profile.name = 'second';
if (profile.id !== 7 || Object.hasOwn(profile, 'note')) throw Error('readonly initialization');
const sparse: Profile = {id: 2, name: 'third'};
if (!equivalent(Key({id: 1, label:'old'}), Key({id: 1, label:'new'}))) throw Error('custom equality');
if (!statuses()) throw Error('enum equality');
if (!sameQueue([{__tag: 'Ready'}, {__tag: 'Waiting', value: 1}])) throw Error('imported enum array');
import { Row, Secret, Hidden, secret, hidden } from './.tangi/src/types';
if (!Secret.eq(secret(1), secret(1)) || Secret.eq(secret(1), secret(2))) throw Error('opaque struct Eq');
if (!Hidden.eq(hidden(1), hidden(1)) || Hidden.eq(hidden(1), hidden(2)) || 'Present' in Hidden) throw Error('opaque enum Eq');
const row = Row({constructor:'original', text:'present', status:{ok:true,value:1}});
const cleared = Row({...row, text:undefined, status:{ok:true,value:1}});
const rowDelta = Row.diff(row, cleared);
const omittedAlias = Row({constructor:'original', status:{ok:true,value:1}});
if ('text' in omittedAlias || 'text' in cleared) throw Error('alias option presence');
if (rowDelta.text?.before !== 'present' || rowDelta.text.after !== undefined || 'status' in rowDelta || Row.patch(row, {text:rowDelta.text.after}).text !== undefined) throw Error('clear through alias');
const aliasMutation = {text:undefined};
if (Row.patch(row, aliasMutation).text !== undefined || Row.patchWithChanges(row, aliasMutation).value.text !== undefined) throw Error('variable alias mutation');
const renamedMutation = {constructor:'renamed'};
if (Row.patch(row, renamedMutation).constructor !== 'renamed') throw Error('constructor mutation');
const failed = Row({...row, status:{ok:false,error:'offline'}});
if (!Row.eq(failed, Row({...row, status:{ok:false,error:'offline'}})) || Row.eq(row, failed)) throw Error('Result equality');
let reads = 0;
const inherited = Object.create({constructor:'inherited'});
if (Row.patch(row, inherited) !== row) throw Error('inherited change');
Object.defineProperty(inherited, 'text', {get() { reads++; return 'new'; }});
if (Row.patch(row, inherited).text !== 'new' || reads !== 1) throw Error('change evaluated twice');
const original = User({id:'stable', name:'Ada', prefs:Preferences(), note:'draft'});
const copy = User({...original, prefs:Preferences()});
if (!compare(original, copy) || Object.keys(changes(original, copy)).length || apply(original, {}) !== original) throw Error('empty patch');
const next = User({...original, id:'other', name:'', prefs:Preferences({notify:false,limit:0}), note:undefined});
const delta: User.Changes = changes(original, next);
if ('id' in delta || delta.name?.after !== '' || delta.prefs?.after.notify !== false || delta.prefs.after.limit !== 0 || delta.note?.before !== 'draft' || delta.note.after !== undefined) throw Error(JSON.stringify(delta));
const edited = apply(original, {name:delta.name.after, prefs:delta.prefs.after, note:delta.note.after});
if (edited.id !== 'stable' || edited.name !== '' || edited.prefs.notify || edited.prefs.limit !== 0 || edited.note !== undefined || !original.prefs.notify) throw Error('patch');
if (clear(original).prefs !== original.prefs || clear(original).name !== 'Ada' || clear(original).note !== undefined) throw Error('sharing');
const a = Button({action:()=>{throw Error('called')}}), b = Button({action:()=>{throw Error('called')}});
if (Button.diff(a,b).action?.after !== b.action || Button.patch(a,{}).action !== a.action) throw Error('callbacks');
if (false) {
  // @ts-expect-error Only the constructor may initialize this field.
  sparse.id = 42;
  // @ts-expect-error Optional does not mean writable.
  profile.note = 'updated';
  // @ts-expect-error Identity is not part of this patch.
  User.patch(original, {id:'replacement'});
  // @ts-expect-error A nested patch must still respect the field type.
  User.patch(original, {prefs:{limit:'unlimited'}});
  // @ts-expect-error Alias options still reject values of the wrong type.
  Row({constructor:'original', text:42, status:{ok:true,value:1}});
  // @ts-expect-error A constructor-named mutation field must retain its string type.
  Row.patch(row, {constructor:42});
  // @ts-expect-error Unknown mutation keys are not accepted.
  Row.patch(row, {text:'new', unexpected:true});
  const invalidMutation = {text:'new', unexpected:true};
  // @ts-expect-error Unknown mutation keys are not accepted through variables.
  Row.patch(row, invalidMutation);
  const invalidConstructor = {constructor:42};
  // @ts-expect-error Variables cannot bypass constructor field type checks.
  Row.patch(row, invalidConstructor);
  // @ts-expect-error Required constructor fields cannot be cleared.
  Row.patch(row, {constructor:undefined});
}
"#).unwrap();
    let checked = Command::new("bun")
        .current_dir(dir)
        .arg(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../node_modules/typescript/bin/tsc"),
        )
        .args([
            "--strict",
            "--noEmit",
            "--skipLibCheck",
            "--exactOptionalPropertyTypes",
            "--target",
            "esnext",
            "--module",
            "esnext",
            "--moduleResolution",
            "bundler",
            "test.ts",
        ])
        .output()
        .unwrap();
    assert!(
        checked.status.success(),
        "{}{}",
        String::from_utf8_lossy(&checked.stdout),
        String::from_utf8_lossy(&checked.stderr)
    );
    let output = Command::new("bun")
        .current_dir(dir)
        .arg("test.ts")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn invalid_patch_choices_are_rejected_before_emission() {
    let root = tempfile::tempdir().unwrap();
    for (source, expected) in [
        (
            "#[derive(Patch)] #[patch(skip: [missing])] struct Item { id: number }",
            "missing",
        ),
        (
            "#[derive(Patch)] #[patch(nested: [id])] struct Item { id: number }",
            "nested",
        ),
        (
            "#[derive(Patch)] struct Item { id: number }\nfn bad(a: Item) { a.patch({ id: None }) }",
            "id",
        ),
        ("#[derive(Eq)] struct Item { run: () -> number }", "Eq"),
    ] {
        fs::write(root.path().join("bad.tg"), source).unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_tangi"))
            .current_dir(root.path())
            .args(["check", "bad.tg"])
            .output()
            .unwrap();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            !output.status.success() && text.contains(expected),
            "{source}: {text}"
        );
    }
}
