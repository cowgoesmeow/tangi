# Tangi 0.41 — compiler and interop contracts

Compiler `0.41.0`, extension `cowgoesmoo.tangi@0.41.0`, sources `.tg`. Pin with `mise use github:cowgoesmeow/tangi@0.41.0`. [Runnable propagation and chaining cases](https://tangi.cowgoesmoo.org/language/chains/) · [Examples and command reference](https://tangi.cowgoesmoo.org/llms-full.txt)

## Effects and failure

- `p.await`: `Promise<T> → T` in a function body. Infers async, including in an arrow. `p.await?` is equivalent to `p |> await?`. It awaits once, then propagates `Err` or `None` from the enclosing function. A bare `?` on a promise is E005. Neither form converts rejection to an error value. No suspension or propagation in parameter defaults.
- `obj.await()` remains a method call. Read a data property with `const { await: value } = obj`. Bare `obj.await` means suspension.
- `Result<T,E>?` yields `T` on success. Unannotated returns combine propagated and final errors; an absent constructor slot contributes `never`, a real `unknown` remains unknown. Declared returns must cover all paths. Return `Ok(value)` or `Some(value)` explicitly. Widen a mutable binding at declaration before writing another variant.
- `Option<T>?` propagates absence, not an invented error. Use `option |> Option.toResult(error)?` in a Result function. `Some(null)` is present. For arbitrary generic payloads including `undefined`, use a tagged enum. `Some(x)` erases to `x`.
- `Result.map/mapErr/flatMap/orElse` and `Option.map/flatMap/orElse` accept synchronous or known promise-returning callbacks. A promised receiver or async callback yields one outer promise, even on a skipped track. Dot, pipe and module calls share this rule. Use `flatMap` for a callback returning the same container. `Array.map` preserves individual promises. `Ok(p)` stores a promise; wrap it in a record to store it inside a promised Option.
- `Result.withError(result, replacement)` retains success and replaces failure. The argument is eager. `mapErr` calls the mapper only on failure. `collect` accumulates independent failures in order with one common error type.

```tangi
export fn checkout(quantity: Result<number, string>, price: () -> Promise<Result<number, number>>) {
    const count = quantity?
    const cents = price().await?
    Ok(count * cents)
}
```

Inferred: `Promise<Result<number, string | number>>`. Invalid quantity skips `price`. [Executable comparison](https://tangi.cowgoesmoo.org/language/errors/#preserve-different-failure-reasons).

## Data and TypeScript

- [Functions](https://tangi.cowgoesmoo.org/language/tour/#name-the-inputs-you-use): `fn show({ name: label }: User): string { label }`. Named parameters need a type. Callbacks can infer one from context. `(_, item) => item` discards position one without changing arity. Named functions can call later functions; do not assume top-level values are initialized before their declaration.
- [Collections](https://tangi.cowgoesmoo.org/language/data/#index-a-delivery-by-sku): `Array.indexBy(xs, (x) => x.id)` gives `Map<K,T>`; `Array.toMap(xs, (x) => (x.id, x.stock))` gives `Map<K,V>`. Last value wins, first insertion order stays. Use `Map.get` for an optional lookup.
- [Imported contracts](https://tangi.cowgoesmoo.org/projects/interop/#check-a-request-before-sending-it): field types survive generic impls and nested pipes. Contextual object literals check required fields, literal unions and nested values. Quote punctuation: `{ "Content-Type": "application/json" }`. A browser module with Web APIs can return `Response.json({ accepted: true }, { status: 201 })`. `import trusted` changes exception handling, not type checking.
- `note?: string | null` reads as `Option<string | null>`. Preserve undefined vs null. Read fixed readonly tuples positionally. Use a TypeScript adapter for optional/rest tuple elements and for narrowing arbitrary foreign discriminants. Check downstream declarations with `tsc --strict --exactOptionalPropertyTypes --noUncheckedIndexedAccess` and execute a consumer; a type-only check cannot prove the method exists at runtime.

### TypeScript boundary support

Direct means a checked call or read. An adapter keeps operations that require TypeScript narrowing, validation or construction in a TypeScript module.

| What you need                                                                           | Support                         | How to use it                                                                                                                                                                                                 |
| --------------------------------------------------------------------------------------- | ------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Generic defaults, constraints and overloads                                             | Direct                          | Pass concrete arguments. Callback results flow through pipes and promises. Omit a trailing optional argument or supply `Some(value)` when its parameter is an `Option`. Rest arguments are individual values. |
| Missing fields and updates                                                              | Direct                          | Read an optional field as `Option`. Use `Settable` when clearing a field with `null` differs from leaving it unchanged.                                                                                       |
| Readonly arrays and fixed tuples                                                        | Direct for reads                | Let the return type infer. A mutable annotation doesn't copy a value and may pass Tangi but fail strict TypeScript. For a mutable array, return `Array.from(values)` in a TS adapter.                         |
| `{ [key: string]: number }`, including `readonly`                                       | Direct for reads                | `Record.get(scores, key)` returns an `Option<number>`. A missing key is absent; a stored zero is present.                                                                                                     |
| Numeric or mixed field/index signatures                                                 | Unsupported as a plain `Record` | Expose a typed lookup in TypeScript. Check own keys if inherited keys must count as missing.                                                                                                                  |
| Concrete literal arms, `Pick`, `Partial` and mapped records                             | Direct for known fields         | Forward the typed record. For native Tangi unions, use `match` to narrow each branch.                                                                                                                         |
| Narrowing a foreign union with `if row.kind == "ready"`                                 | Adapter                         | Tangi doesn't implement TypeScript's flow analysis for arbitrary discriminants. Narrow in TypeScript as below.                                                                                                |
| Recursive records, re-exported aliases, closed record intersections and generic results | Direct                          | Package the declaration and its dependencies. Satisfy **both** sides of an intersection.                                                                                                                      |
| Branded IDs and grouped types like `(A \| B) & Flags`                                   | Adapter for construction        | Use an SDK validator or factory. Forward its result rather than passing a plain string or rebuilding the union from a literal. Parenthesized TS type expressions aren't Tangi syntax.                         |
| Schema methods and callbacks                                                            | Direct for checked signatures   | Zod `parse`, `safeParse` and `transform` and TanStack Query `select` infer the tested payloads. React's event context belongs to the element; keep JSX tooling in your framework.                             |
| Query builders and HTTP lifecycles                                                      | Adapter                         | Keep Kysely or Drizzle query construction and Hono handler setup in TypeScript. Pass typed inputs and return the selected data, not the builder.                                                              |

## Tooling

- Check without running code: `tangi check --diagnostics-json src/`. Parse stderr as newline-delimited records with `type: "diagnostic"`; line and UTF-8 byte column are 1-based. Keep the exit status and non-JSON errors. `tangi explain E005 --json` returns `{schema:1,code,help}` offline. Unknown codes fail.
- Preview with `tangi preview FILE < buffer.tg`; FILE sets the resolution context. Read checked TypeScript from stdout. Only execute trusted saved programs: `tangi run FILE [--host bun|node] [-- ARGS...]`. The default is Bun. No host installation; the child exit status propagates.
- [CLI](https://tangi.cowgoesmoo.org/reference/cli/): run `tangi fmt --check src/`, `tangi check src/` and `tangi build src/`. A formatting skip reports the reason, line and UTF-8 byte column. Correct original source, not generated TypeScript. Mapped TS errors retain generated coordinates. `tangi build --timings=json` distinguishes validated cache reuse from a fresh build.
- [Editor](https://tangi.cowgoesmoo.org/projects/editor/#check-and-test-while-editing): restart the matching language server after upgrading. Run `tangi check --watch` and `tangi test --watch` in separate terminals. The test watcher does not check every module. In trusted folders, `tangi.compiler.autoInstall` defaults to `always` (verified managed compiler on supported platforms); use `prompt` or `never` in user settings. Explicit paths and project pins take precedence.
- Execute: `tangi run FILE [--host bun|node] [-- ARGS...]` compiles the saved runtime graph in a temporary directory, forwards arguments and status, defaults to Bun, and never installs a host. Do not execute untrusted code. `tangi preview FILE` reads unsaved source on stdin, resolves imports relative to FILE, and writes checked TypeScript to stdout without replacing artifacts.
- Editor: VS Code family (Open VSX or VSIX), Neovim, Zed and Helix. Single-file VS Code Restricted Mode is isolated; full projects require trust. LSP: `textDocument/inlayHint` and operator hover report pipeline input and propagation types. Version pins take precedence over managed patch updates.
- [Release and checksums](https://github.com/cowgoesmeow/tangi/releases/tag/v0.41.0): if mise has not indexed the tag, use `MISE_USE_VERSIONS_HOST=false mise install github:cowgoesmeow/tangi@0.41.0`. Verify `mise exec -- tangi --version` prints `tangi 0.41.0`.
