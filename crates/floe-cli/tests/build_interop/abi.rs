//! Directional erased-Option ABI contracts against real foreign signatures.
use super::{compile, fixture, run_checked};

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
            "main.fl",
            r#"import trusted { nullable, undef, optional, nested, patch } from "wire"
import { later } from "wire"
export let nullSlot(value: Option<number>) -> Option<number> = { nullable(value) }
export let undefinedSlot(value: Option<number>) -> Option<number> = { undef(value) }
export let optionalSlots(first: Option<number>, second: Option<number>) -> number = { optional(first, second) }
export let nestedSlots(values: Array<Option<number>>) -> Array<Option<number>> = { nested<number>(values) }
export let patchSlot(value: Settable<number>) = { patch({ value: value }) }
export async let delayed(value: Option<number>) -> Result<Option<number>, Error> = { later(value) |> await }
"#,
        ),
    ]);
    compile(dir.path(), "main.fl");
    let actual = run_checked(
        dir.path(),
        r#"
import { nullSlot, undefinedSlot, optionalSlots, nestedSlots, delayed, patchSlot } from './main';
async function check() {
for (const absent of [null, undefined]) {
  if (nullSlot(absent) !== undefined || undefinedSlot(absent) !== undefined) throw new Error('canonical None');
  if (optionalSlots(absent, absent) !== 0 || optionalSlots(absent, 4) !== 2) throw new Error('optional arguments');
  const nested: Array<number | null | undefined> = nestedSlots([absent, 0, 3]);
  if (nested[0] !== undefined || nested[1] !== 0 || nested[2] !== 3) throw new Error('nested conversion');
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
