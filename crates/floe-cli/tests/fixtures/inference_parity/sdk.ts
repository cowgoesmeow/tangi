export function identity<T>(value: T): T { return value; }
export function transform<T, U>(values: T[], project: (value: T) => U): U[] {
  return values.map(project);
}
export function apply<T, U>(value: T, project: (value: T) => U): U { return project(value); }
export function describe(value: string): number;
export function describe(value: number): string;
export function describe(value: string | number): number | string {
  return typeof value === 'string' ? value.length : `number:${value}`;
}
export function constrained<T extends { name: string }>(value: T): T { return value; }
export function defaulted<T = string>(value?: T): T | undefined { return value; }
export function optional(value: string, suffix?: string): string { return value + (suffix ?? '!'); }
export function rest(prefix: string, ...values: number[]): string { return prefix + values.join(','); }
export function promised<T, U>(value: Promise<T>, project: (value: T) => U): Promise<U> {
  return value.then(project);
}
