export const isOk = result => result.ok;
export const isErr = result => !result.ok;
export const matchResult = (result, handlers) => result.ok ? handlers.Ok(result.value) : handlers.Err(result.error);
export const isSome = value => value !== null && value !== undefined;
export const isNone = value => value === null || value === undefined;
export const matchOption = (value, handlers) => isSome(value) ? handlers.Some(value) : handlers.None();
export const unwrapOr = (value, fallback) => isSome(value) ? value : fallback;
export const isTag = (value, tag) => value.__tag === tag;
export const matchTag = (value, handlers) => handlers[value.__tag](value);
