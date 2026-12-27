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
