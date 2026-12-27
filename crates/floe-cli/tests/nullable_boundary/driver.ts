import { nullBool, undefinedNumber, optionalText, patchBool, fields, copyFields, foreignFlag, classifyFlag, classifyCount, classifyText } from './main';
function equal(actual: unknown, expected: unknown, label: string) {
  if (!Object.is(actual, expected)) throw Error(`${label}: ${String(actual)} != ${String(expected)}`);
}
for (const absent of [null, undefined]) {
  equal(nullBool(absent), undefined, 'null-only return canonicalizes absence');
  equal(undefinedNumber(absent), undefined, 'undefined-only return canonicalizes absence');
  equal(optionalText(absent), undefined, 'optional argument absence');
  equal(classifyFlag(absent), -1, 'absent boolean');
  equal(classifyCount(absent), -1, 'absent number');
  equal(classifyText(absent), 'absent', 'absent text');
}
equal(nullBool(false), false, 'false crosses both boundaries');
equal(undefinedNumber(0), 0, 'zero crosses both boundaries');
equal(optionalText(''), '', 'empty text crosses both boundaries');
equal(classifyFlag(false), 0, 'false is Some');
equal(classifyCount(0), 0, 'zero is Some');
equal(classifyText(''), '', 'empty text is Some');
equal(foreignFlag(0), undefined, 'foreign missing field');
equal(foreignFlag(1), undefined, 'foreign explicit undefined field');
equal(foreignFlag(2), false, 'foreign false field');
const missing: { flag?: boolean | null; count?: number | null; text?: string | null } = {};
const explicit: { flag: undefined; count: undefined; text: undefined } = { flag: undefined, count: undefined, text: undefined };
equal(Object.hasOwn(missing, 'flag'), false, 'source missing');
equal(Object.hasOwn(explicit, 'flag'), true, 'source explicit undefined');
for (const input of [missing, explicit]) {
  const output = fields(input.flag, input.count, input.text);
  for (const key of ['flag', 'count', 'text']) equal(Object.hasOwn(output, key), false, 'Unchanged omits key');
  for (const key of ['flag', 'count', 'text']) equal(Object.hasOwn(copyFields(input), key), false, 'incoming absent fields normalize to omission');
}
const clear = fields(null, null, null);
const concrete = fields(false, 0, '');
for (const key of ['flag', 'count', 'text'] as const) {
  equal(Object.hasOwn(clear, key), true, 'Clear has own key');
  equal(clear[key], null, 'Clear preserves null');
  equal(Object.hasOwn(concrete, key), true, 'Value has own key');
}
equal(concrete.flag, false, 'field false');
equal(concrete.count, 0, 'field zero');
equal(concrete.text, '', 'field empty');
equal(Object.hasOwn(patchBool(undefined), 'flag'), false, 'foreign optional omits unchanged');
equal(patchBool(null).flag, null, 'foreign optional preserves clear');
equal(copyFields(clear).flag, null, 'incoming record null is Clear');
equal(copyFields(concrete).flag, false, 'incoming record false is Value');
equal(patchBool(false).flag, false, 'foreign optional preserves false');
// These must remain errors in the generated public signatures, not widen to any.
if (false) {
  // @ts-expect-error boolean Option does not accept a number
  nullBool(0);
  // @ts-expect-error number Option does not accept false
  undefinedNumber(false);
  // @ts-expect-error string Option does not accept a number
  optionalText(0);
  // @ts-expect-error nullable boolean field does not accept a string
  fields('', 0, '');
}
