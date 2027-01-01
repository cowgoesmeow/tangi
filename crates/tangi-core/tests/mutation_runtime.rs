#![cfg(feature = "native")]

use tangi_core::build::PackageCompiler;

#[test]
fn sparse_mutations_keep_presence_and_effective_history() {
    let source = r#"
#[derive(Patch)]
export struct User { name: string, nickname: Option<string>, nullable: string | null }
export fn update(user: User, mutation: User.Mutation): User { user.patch(mutation) }
export fn recorded(user: User, mutation: Mutation<User>) { user.patchWithChanges(mutation) }
export fn recordedStatic(user: User, mutation: Mutation<User>) { User.patchWithChanges(user, mutation: mutation) }
export fn updateStatic(user: User, mutation: Mutation<User>): User { User.patch(user, mutation: mutation) }
export fn difference(before: User, after: User): Changes<User> { User.diff(before, after) }
export fn merge(left: Mutation<User>, right: Mutation<User>): Mutation<User> { Mutation.merge(left, right) }
export fn forward(changes: Changes<User>): Mutation<User> { Changes.forward(changes) }
export fn reverse(changes: Changes<User>): Mutation<User> { Changes.reverse(changes) }
export fn compose(first: Changes<User>, second: Changes<User>): Changes<User> { Changes.compose(first, second) }
export fn keys(mutation: Mutation<User>) { Mutation.keys(mutation) }
export fn touches(mutation: Mutation<User>, key: string): boolean { Mutation.touches(mutation, key) }
export fn pick(mutation: Mutation<User>, keys: Array<string>): Mutation<User> { Mutation.pick(mutation, keys) }
export fn entries(mutation: Mutation<User>) { Mutation.entries(mutation) }
export fn empty(mutation: Mutation<User>): boolean { Mutation.isEmpty(mutation) }
export fn clearing(value: Option<string>): FieldMutation<string> { FieldMutation.fromOption(value, onNone: FieldMutation.clear()) }
export fn preserving(value: Option<string>): FieldMutation<string> { FieldMutation.fromOption(value, onNone: FieldMutation.unchanged()) }
"#;
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("producer.tg");
    std::fs::write(&path, source).unwrap();
    let output = PackageCompiler::new(root.path().to_owned())
        .in_revision()
        .compile_file(&path, source.into());
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
    std::fs::write(root.path().join("producer.ts"), &output.code).unwrap();
    std::fs::write(root.path().join("run.ts"), r#"
import { update, recorded, recordedStatic, updateStatic, difference, merge, forward, reverse, compose, keys, touches, pick, entries, empty, clearing, preserving } from './producer.ts';
const original = { name: 'Ada', nickname: 'A', nullable: 'present' };
if (update(original, {}) !== original) throw Error('empty mutation changed identity');
let rejected = false;
try { update(original, {name: undefined}); } catch (error) { rejected = error instanceof TypeError; }
if (!rejected) throw Error('invalid JS input cleared a required field');
if (update(original, {name: 'Ada'}) !== original) throw Error('equal assignment changed identity');
const inherited = Object.create({name: 'ignored', nickname: undefined});
if (update(original, inherited) !== original) throw Error('inherited mutation applied');
const result = recorded(original, {nickname: undefined, nullable: null});
if (result.value.nickname !== undefined || result.value.nullable !== null) throw Error('clear/null conflated');
if (Object.hasOwn(result.value, 'nickname')) throw Error('clear did not remove the field');
if (original.nickname !== 'A' || original.nullable !== 'present') throw Error('input mutated');
if (result.changes.nickname?.before !== 'A' || result.changes.nickname.after !== undefined) throw Error('clear history lost');
if (!Object.hasOwn(result.changes.nickname, 'after')) throw Error('undefined history omitted');
if (result.changes.nullable?.before !== 'present' || result.changes.nullable.after !== null) throw Error('null history lost');
if (Object.hasOwn(result.changes, 'name')) throw Error('unchanged history emitted');
if (Object.keys(difference(original, original)).length) throw Error('identity diff nonempty');
const noop = recorded(original, {nickname: 'A'});
if (noop.value !== original || Object.keys(noop.changes).length) throw Error('no-op history');
const staticResult = recordedStatic(original, {nickname: undefined, nullable: null});
if (Object.hasOwn(staticResult.value, 'nickname') || staticResult.value.nullable !== null) throw Error('static patchWithChanges lost clear/null');
if (staticResult.changes.nickname?.before !== 'A' || !Object.hasOwn(staticResult.changes.nickname, 'after')) throw Error('static patchWithChanges lost history');
if (updateStatic(original, {}) !== original) throw Error('static empty mutation changed identity');
const intent = merge({name: 'new', nickname: 'B'}, {nickname: undefined});
if (!touches(intent, 'nickname') || intent.nickname !== undefined || keys(intent).length !== 2) throw Error('merge clear presence');
const selected = pick(intent, ['nickname']);
if (!Object.hasOwn(selected, 'nickname') || keys(selected).length !== 1 || entries(selected)[0][1] !== undefined) throw Error('pick/entries lost clear');
if (!empty({}) || empty(selected)) throw Error('empty mutation check');
const applied = update(original, forward(result.changes));
if (applied.nickname !== undefined || applied.nullable !== null) throw Error('forward history');
const restored = update(result.value, reverse(result.changes));
if (restored.nickname !== 'A' || restored.nullable !== 'present') throw Error('reverse history');
if (Object.keys(compose(result.changes, difference(result.value, original))).length) throw Error('compose net no-op');
if (clearing(undefined).tag !== 'Clear' || preserving(undefined).tag !== 'Unchanged') throw Error('fromOption none intent');
const assigned = clearing('value');
if (assigned.tag !== 'Assign' || assigned.value !== 'value') throw Error('fromOption assignment');
"#).unwrap();
    let run = std::process::Command::new("bun")
        .arg("run.ts")
        .current_dir(root.path())
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}\n{}{}",
        output.code,
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
}

#[test]
fn mutation_required_fields_cannot_be_cleared_or_assigned_null() {
    for mutation in [
        "const mutation: User.Mutation = {name: None}",
        "const mutation: User.Mutation = {name: null}",
        "fn clear(mutation: Mutation<User>) { mutation.name = None }",
        "fn clear(user: User, input: { name: Option<string> }) { user.patch(input) }",
    ] {
        let source = format!("#[derive(Patch)] struct User {{ name: string }}\n{mutation}\n");
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("invalid.tg");
        std::fs::write(&path, &source).unwrap();
        let output = PackageCompiler::new(root.path().to_owned())
            .in_revision()
            .compile_file(&path, source.into());
        assert!(output.has_errors(), "accepted invalid mutation {mutation}");
    }
}

#[test]
fn nested_history_and_readonly_patches_replay_with_hygienic_selection() {
    let source = r#"
#[derive(Patch)]
export struct Child { readonly id: number, readonly nick: Option<string> }
#[derive(Patch)]
#[patch(nested: [child])]
export struct Parent { readonly id: number, child: Child }
export fn update(value: Parent, mutation: Mutation<Parent>): Parent { value.patch(mutation) }
export fn recorded(value: Parent, mutation: Mutation<Parent>) { value.patchWithChanges(mutation) }
export fn difference(before: Parent, after: Parent): Changes<Parent> { Parent.diff(before, after) }
export fn forward(history: Changes<Parent>): Mutation<Parent> { Changes.forward(history) }
export fn reverse(history: Changes<Parent>): Mutation<Parent> { Changes.reverse(history) }
export fn compose(first: Changes<Parent>, second: Changes<Parent>): Changes<Parent> { Changes.compose(first, second) }
export fn pick(k: Mutation<Parent>, keys: Array<string>): Mutation<Parent> { Mutation.pick(k, keys) }
export fn pickChanges(k: Changes<Parent>, keys: Array<string>): Changes<Parent> { Changes.pick(k, keys) }
"#;
    for enabled in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("producer.tg");
        std::fs::write(&path, source).unwrap();
        let (output, _) = tangi_core::optimizer::with_options(
            tangi_core::optimizer::Options {
                enabled,
                explain: false,
            },
            || {
                PackageCompiler::new(root.path().to_owned())
                    .in_revision()
                    .compile_file(&path, source.into())
            },
        );
        assert!(!output.has_errors(), "{:?}", output.diagnostics);
        std::fs::write(root.path().join("producer.ts"), &output.code).unwrap();
        std::fs::write(root.path().join("run.ts"), r#"
import { Parent, update, recorded, difference, forward, reverse, compose, pick, pickChanges } from './producer.ts';
const before = { id: 1, child: { id: 2, nick: 'A' } };
const after = { id: 3, child: { id: 4 } };
const check = (actual: Parent, expected: Parent) => {
  if (actual.id !== expected.id || actual.child.id !== expected.child.id ||
      actual.child.nick !== expected.child.nick ||
      Object.hasOwn(actual.child, 'nick') !== Object.hasOwn(expected.child, 'nick')) throw Error('replay mismatch');
};
const history = difference(before, after);
check(update(before, forward(history)), after);
check(update(after, reverse(history)), before);
const recording = recorded(before, {id: 3, child: {id: 4, nick: undefined}});
check(recording.value, after);
check(update(before, forward(recording.changes)), after);
check(update(after, reverse(recording.changes)), before);
if (before.child.nick !== 'A' || before.id !== 1) throw Error('readonly input mutated');
const selected = pick({id: 9, child: {nick: undefined}}, ['child']);
if (!Object.hasOwn(selected, 'child') || Object.hasOwn(selected, 'id') ||
    !Object.hasOwn(selected.child!, 'nick')) throw Error('Mutation.pick captured its operand');
const selectedHistory = pickChanges(history, ['child']);
if (!Object.hasOwn(selectedHistory, 'child') || Object.hasOwn(selectedHistory, 'id')) throw Error('Changes.pick captured its operand');
check(update(before, forward(selectedHistory)), {id: 1, child: after.child});
const middle = {id: 2, child: {id: 3, nick: 'B'}};
const combined = compose(difference(before, middle), difference(middle, after));
check(update(before, forward(combined)), after);
check(update(after, reverse(combined)), before);
check(update(after, forward(difference(after, before))), before);
check(update(before, reverse(difference(after, before))), after);
const typed: Parent.Mutation = {id: 7, child: {id: 8, nick: undefined}};
update(before, typed);
const owner: Parent = before;
// @ts-expect-error readonly owner contract remains intact
owner.id = 7;
"#).unwrap();
        let tsc = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../node_modules/typescript/bin/tsc");
        let check = std::process::Command::new("bun")
            .arg(tsc)
            .args([
                "--strict",
                "--noEmit",
                "--target",
                "ES2022",
                "--module",
                "ESNext",
                "--moduleResolution",
                "bundler",
                "--allowImportingTsExtensions",
                "run.ts",
            ])
            .current_dir(root.path())
            .output()
            .unwrap();
        assert!(
            check.status.success(),
            "{}\n{}{}",
            output.code,
            String::from_utf8_lossy(&check.stdout),
            String::from_utf8_lossy(&check.stderr)
        );
        let run = std::process::Command::new("bun")
            .arg("run.ts")
            .current_dir(root.path())
            .output()
            .unwrap();
        assert!(
            run.status.success(),
            "{}\n{}{}",
            output.code,
            String::from_utf8_lossy(&run.stdout),
            String::from_utf8_lossy(&run.stderr)
        );
    }
}
