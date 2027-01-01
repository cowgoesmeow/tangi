//! Directional erased-Option ABI contracts against real foreign signatures.
use super::{compile, fixture, run_checked};

#[test]
fn nullable_defaults_distinguish_omission_from_present_values() {
    let dir = fixture(&[(
        "main.tg",
        r#"
export fn patch(edits: Record<string, boolean>, old: boolean | null) {
    Record.get(edits, "email") |> Option.unwrapOr(old)
}
export fn read(x: Option<boolean | null>) { Option.unwrapOr(x, true) }
export fn lazy(x: Option<boolean>, fallback: () -> boolean | null) { x |> Option.unwrapOrElse(fallback) }
export fn recover(x: Result<number, string>) { x |> Result.unwrapOrElse((_) => null) }
"#,
    )]);
    compile(dir.path(), "main.tg");
    let output = run_checked(
        dir.path(),
        r#"
import { patch, read, lazy, recover } from './main';
for (const old of [true, false, null]) {
  const saved: boolean | null = patch({}, old);
  if (saved !== old || patch({email:false}, old) !== false || patch({email:true}, old) !== true) throw Error('patch');
}
if (read(null) !== null || read(undefined) !== true) throw Error('present null');
if (lazy(false, () => { throw Error('unexpected fallback') }) !== false || lazy(undefined, () => null) !== null) throw Error('lazy');
if (recover({ok:false, error:'missing'}) !== null || recover({ok:true, value:0}) !== 0) throw Error('result');
console.log('preserved');
"#,
    );
    assert_eq!(output.trim(), "preserved");
}

#[test]
fn null_only_undefined_optional_and_nested_generic_boundaries() {
    let dir = fixture(&[
        (
            "node_modules/wire/package.json",
            r#"{"name":"wire","version":"1.0.0","main":"index.js","types":"index.d.ts"}"#,
        ),
        (
            "node_modules/wire/index.d.ts",
            r#"
export function quoted(): "a\"b" | undefined;
export function nullable(value: number | null): number | null;
export function undef(value: number | undefined): number | undefined;
export function optional(first?: number, second?: number): number;
export function nested<T>(value: ReadonlyArray<T | null>): Array<T | null>;
export function later(value: number | null): Promise<number | null>;
export function patch(value: { value?: number | null }): { value?: number | null };
"#,
        ),
        (
            "node_modules/wire/index.js",
            r#"
exports.quoted = () => 'a"b';
exports.nullable = value => { if (value === undefined) throw new Error('expected null'); return value; };
exports.undef = value => { if (value === null) throw new Error('expected undefined'); return value; };
exports.optional = function(first, second) {
  if (first === undefined && second === undefined && arguments.length !== 0) throw new Error('trailing absence');
  if (second === 4 && (arguments.length !== 2 || first !== undefined)) throw new Error('positional hole');
  return arguments.length;
};
exports.nested = values => { if (values.some(v => v === undefined)) throw new Error('nested undefined'); return values; };
exports.later = value => Promise.resolve(exports.nullable(value));
exports.patch = value => { if (Object.hasOwn(value, 'value') && value.value === undefined) throw new Error('present undefined'); return value; };
"#,
        ),
        (
            "main.tg",
            r#"import { quoted, nullable, undef, optional, nested, patch } from "wire"
import { later } from "wire"
export fn quotedSlot(): Option<string> { quoted() }
export fn nullSlot(value: Option<number | null>): Option<number | null> { Option.fromNullable(nullable(Option.toNullable(value))) }
export fn requiredNullSlot(value: number | null): number | null { nullable(value) }
export fn presentSlot(value: Option<number | null>): boolean { match value { Some(_) -> true, None -> false } }
export fn undefinedSlot(value: Option<number>): Option<number> { undef(value) }
export fn optionalSlots(first: Option<number>, second: Option<number>): number { optional(first, second) }
export fn nestedSlots(values: Array<number | null>): Array<number | null> { nested<number>(values) }
export fn patchSlot(value: Settable<number>) { patch({ value: value }) }
export async fn delayed(value: Option<number | null>): Result<Option<number>, Error> { Ok(Option.fromNullable(Result.try(() => later(Option.toNullable(value)), mapErr: Error.fromUnknown).await?)) }
"#,
        ),
    ]);
    compile(dir.path(), "main.tg");
    let actual = run_checked(
        dir.path(),
        r#"
import { quotedSlot, nullSlot, requiredNullSlot, presentSlot, undefinedSlot, optionalSlots, nestedSlots, delayed, patchSlot } from './main';
async function check() {
if (quotedSlot() !== 'a"b') throw new Error('quoted literal');
if (nullSlot(null) !== undefined || nullSlot(undefined) !== undefined) throw new Error('explicit nullable conversion');
if (requiredNullSlot(null) !== null || requiredNullSlot(0) !== 0) throw new Error('required nullable call and return');
if (!presentSlot(null) || presentSlot(undefined) || !presentSlot(0)) throw new Error('null must remain present');
if (undefinedSlot(undefined) !== undefined) throw new Error('undefined None');
if (optionalSlots(undefined, undefined) !== 0 || optionalSlots(undefined, 4) !== 2) throw new Error('optional arguments');
const nested: Array<number | null> = nestedSlots([null, 0, 3]);
if (nested[0] !== null || nested[1] !== 0 || nested[2] !== 3) throw new Error('required nested null');
for (const absent of [null, undefined]) {
  const result = await delayed(absent);
  if (!result.ok || result.value !== undefined) throw new Error('successful async payload');
}
if (nullSlot(0) !== 0 || undefinedSlot(0) !== 0) throw new Error('falsy payload');
if (Object.hasOwn(patchSlot(undefined), 'value')) throw new Error('Unchanged must omit own key');
if (patchSlot(null).value !== null || patchSlot(0).value !== 0) throw new Error('Clear or Value');
console.log('directional ABI');
}
check().catch(error => { throw error; });
"#,
    );
    assert_eq!(actual.trim(), "directional ABI");
}

#[test]
fn nullable_rest_after_required_prefix_is_strict_with_empty_call_first() {
    check_nullable_rest(
        "const empty = sum(\"x\")\nconst values = sum(\"x\", Option.toNullable<number>(None), Option.toNullable(Some(2)))",
    );
}

#[test]
fn nullable_rest_after_required_prefix_is_strict_with_values_call_first() {
    check_nullable_rest(
        "const values = sum(\"x\", Option.toNullable<number>(None), Option.toNullable(Some(2)))\nconst empty = sum(\"x\")",
    );
}

fn check_nullable_rest(calls: &str) {
    let source = format!(
        "import {{ sum }} from \"wire\"\n\
         export fn check(): (number, number) {{\n{calls}\n(empty, values)\n}}"
    );
    let dir = fixture(&[
        (
            "node_modules/wire/package.json",
            r#"{"name":"wire","version":"1.0.0","main":"index.js","types":"index.d.ts"}"#,
        ),
        (
            "node_modules/wire/index.d.ts",
            "export function sum(label: string, ...values: (number | null)[]): number;",
        ),
        (
            "node_modules/wire/index.js",
            r#"exports.sum = (label, ...values) => {
  if (label !== "x" || values.some(value => value === undefined)) throw Error("invalid ABI");
  return values.reduce((total, value) => total + (value === null ? 10 : value), 0);
};"#,
        ),
        ("main.tg", &source),
    ]);
    compile(dir.path(), "main.tg");
    let actual = run_checked(
        dir.path(),
        "import { check } from './main';\n\
         const result: readonly [number, number] = check();\n\
         if (result[0] !== 0 || result[1] !== 12) throw Error('nullable rest');\n\
         console.log('nullable rest');",
    );
    assert_eq!(actual.trim(), "nullable rest");
}
