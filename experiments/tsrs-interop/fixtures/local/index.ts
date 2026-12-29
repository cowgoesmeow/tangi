export function identity<T>(value: T): T { return value; }
export function select(x: string): number;
export function select(x: number): string;
export function select(x: string | number): number | string {
  return typeof x === 'string' ? x.length : String(x);
}
export const a = identity({ id: 1, name: 'Tangi' });
export const b = select('hello');
export const c = select(42);
