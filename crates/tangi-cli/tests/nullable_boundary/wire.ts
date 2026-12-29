export function nullable(value: boolean | null): boolean | null {
  if (value === undefined) throw Error('null-only foreign argument received undefined');
  return value;
}
export function undef(value: number | undefined): number | undefined {
  if (value === null) throw Error('undefined-only foreign argument received null');
  return value;
}
export function optional(value?: string): string | undefined {
  if (value === null) throw Error('optional foreign argument received null');
  if (value === undefined && arguments.length !== 0) throw Error('absent trailing argument not omitted');
  return value;
}
export function patch(value: { flag?: boolean | null }): { flag?: boolean | null } {
  if (Object.hasOwn(value, 'flag') && value.flag === undefined) throw Error('unchanged field not omitted');
  return value;
}

export function optionalFlag(mode: number): { flag?: boolean | undefined } {
  if (mode === 0) return {};
  if (mode === 1) return { flag: undefined };
  return { flag: false };
}