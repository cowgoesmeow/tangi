export function constrained<T extends { id: number }>(value: T): T { return value; }
export function defaulted<T = string>(): T | undefined { return undefined; }
export function overloaded(value: string): string;
export function overloaded(value: number): number;
export function overloaded(value: string | number): string | number { return value; }
export function contextual(callback: (value: number) => number): number { return callback(21); }
export interface Fields { readonly id: number; label?: string }
export function fields(): Fields { return { id: 7 }; }
export function nullable(value: string | null): string | null { return value; }
export type Conditional<T> = T extends string ? "text" : "other";
export function conditional<T>(value: T): Conditional<T> { return (typeof value === "string" ? "text" : "other") as Conditional<T>; }
export type Result = { kind: "ok"; value: number } | { kind: "error"; message: string };
export function result(): Result { return { kind: "ok", value: 42 }; }
export function consumeResult(value: Result): number { return value.kind === "ok" ? value.value : -1; }
export function unsafeAny(): any { return 7; }
export function unsafeUnknown(): unknown { return 7; }
