type Result<T, E> = { ok: true; value: T } | { ok: false; error: E };
export declare function isOk<T, E>(result: Result<T, E>): result is { ok: true; value: T };
export declare function isErr<T, E>(result: Result<T, E>): result is { ok: false; error: E };
export declare function matchResult<T, E, A, B>(result: Result<T, E>, handlers: { Ok: (value: T) => A; Err: (error: E) => B }): A | B;
export declare function isSome<T>(value: T): value is NonNullable<T>;
export declare function isNone<T>(value: T): value is Extract<T, null | undefined>;
export declare function matchOption<T, A, B>(value: T, handlers: { Some: (value: NonNullable<T>) => A; None: () => B }): A | B;
export declare function unwrapOr<T, F>(value: T, fallback: F): NonNullable<T> | F;
export declare function toNullable<T>(value: T): NonNullable<T> | null;
type IsUnion<T, Whole = T> = T extends Whole ? [Whole] extends [T] ? false : true : never;
export declare function isTag<T extends { __tag: string }, K extends T['__tag']>(value: T, tag: K & (true extends IsUnion<K> ? never : unknown)): value is Extract<T, { __tag: K }>;
export declare function isTag<T extends { __tag: string }>(value: T, tag: T['__tag']): boolean;
export declare function matchTag<T extends { __tag: string }, R>(value: T, handlers: { [K in T['__tag']]: (variant: Extract<T, { __tag: K }>) => R }): R;
/** Select a named variant from a generated tagged union. */
export type Variant<T extends { __tag: string }, K extends T['__tag']> = Extract<T, { __tag: K }>;
/** Require exhaustive handling of a generated union. */
export declare function assertNever(value: never): never;
