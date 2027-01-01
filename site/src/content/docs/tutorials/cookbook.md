---
title: TypeScript migration cookbook
description: Compare npm calls, async failure handling, exhaustive matching and consumer tests.
---

Migrate one boundary at a time, not an entire application. Keep TypeScript transports, framework hooks and deployment scripts until each replacement passes the same consumer tests. Start with the [backend starter](/tutorials/backend/) or [Get started](/start/).

## npm calls and async failures

Dependencies must be installed in the consuming package so Tangi can read their declarations. All JavaScript imports, including npm imports, use native call and exception behavior. Capture a fallible operation with `Result.try`; imports do not change its failure policy.

This complete example uses Node's built-in promise filesystem API (no additional filesystem dependency). A small adapter keeps the many path and encoding overloads out of your application code. It returns the native promise; Tangi chooses where to catch rejection. Save this as `src/boundary.ts`:

```ts title="boundary.ts"
import { readFile as nodeReadFile } from "node:fs/promises";

export async function readText(path: string): Promise<string> {
  return nodeReadFile(path, "utf8");
}
```

For installed npm APIs, capture only calls whose failures the application handles, as described in [interop](/projects/interop/#capture-failure-at-the-boundary). Save only `src/load.tg` for the domain implementation:

Install the pinned npm example dependency:

```sh
bun add --exact nanoid@5.1.6
```

The compiler can report `W_RUNTIME` for Nano ID's runtime dependency graph. Do not suppress it or treat declarations as proof of deployment support: run the consumer in your target runtime and include the installed runtime dependency in the artifact. The example checks the generated and handwritten versions in Bun.

```tangi title="load.tg"
import { readText } from "./boundary.ts"
import { nanoid } from "nanoid"

export fn tokenSize(): number {
    match Result.try(() => nanoid(8)) {
        Ok(id) -> id |> String.length,
        Err(_) -> 0,
    }
}

export async fn load(path: string): string {
    Result.try(() => readText(path), mapErr: (_) => "Unavailable").await
        |> Result.unwrapOrElse((message) => message)
}

export fn displayName(value: Option<string | null>): string {
    match value {
        None -> "not loaded",
        Some(null) -> "anonymous",
        Some(name) -> name,
    }
}
```

```ts title="load.ts"
import { readFile } from "node:fs/promises";
import { nanoid } from "nanoid";

export function tokenSize(): number {
  try {
    return nanoid(8).length;
  } catch {
    return 0;
  }
}

export async function load(path: string): Promise<string> {
  try {
    return await readFile(path, "utf8");
  } catch {
    return "Unavailable";
  }
}

export function displayName(value: string | null | undefined): string {
  if (value === undefined) return "not loaded";
  return value === null ? "anonymous" : value;
}
```

The `await` stays inside TypeScript's `try`: returning the promise without awaiting it would not catch a rejection. In Tangi, `Result.try` captures the adapter's rejection and the mapper chooses its public error message. `.await` waits for the captured result; it does not itself catch native promises. This example deliberately maps all read failures to a public message; a real service should keep structured internal diagnostics without exposing paths or secrets.

Build with `tangi fmt src/load.tg`, `tangi check src` and `bun run build`. Save this root-level consumer and run `bun main.ts`:

```ts title="main.ts"
import { load, tokenSize, displayName } from "#tangi/load";
import { mkdtemp, writeFile, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";

if (tokenSize() !== 8) throw new Error("npm call contract changed");
if (
  displayName(undefined) !== "not loaded" ||
  displayName(null) !== "anonymous" ||
  displayName("") !== ""
)
  throw new Error("Name changed");

const dir = await mkdtemp(join(tmpdir(), "tangi-load-"));
try {
  const file = join(dir, "message.txt");
  await writeFile(file, "Ready");
  const present = await load(file);
  const missing = await load(join(dir, "absent.txt"));
  if (present !== "Ready" || missing !== "Unavailable") throw new Error("Read contract changed");
  console.log(present);
  console.log(missing);
} finally {
  await rm(dir, { recursive: true, force: true });
}
```

```text
Ready
Unavailable
```

The consumer tests both success and rejection with an isolated temporary directory and cleans up even on failure. Swap `#tangi/load` for `./load.ts` to run the same contract against the handwritten TypeScript version. For an npm schema validator, explicitly capture its throwing parse call with `Result.try`, match `Ok`/`Err`, and add malformed-input tests; declarations alone do not validate external JSON.

## Matching and tests

Compare the exhaustive route match and TypeScript switch in the [backend tutorial](/tutorials/backend/). For payload-bearing states, use the [checkout state machine](/tutorials/checkout/). Keep a TypeScript `never` exhaustiveness check when a switch consumes an extensible union. Tangi checks match coverage directly. Neither check proves runtime input is valid: validate incoming data before constructing a domain value.

## Nullable data is not a patch

A nullable display name may mean “anonymous”, while a missing value means “not
loaded”. The displayName function above preserves both states instead of applying a nullish fallback.

If your application
instead treats null as missing, call `Option.fromNullable` explicitly before
using Option helpers. Use `Option.toNullable` only at a null-only destination.
For PATCH input, choose a derived `Mutation<T>`: an own `None` clears an optional field and
an omitted key leaves the field alone. Null assigns only when the field accepts null. Do not collapse these edit instructions with an Option fallback.

## Replace a module manually

With Node and the consuming project's pinned TypeScript installed, snapshot the original public entry:

```sh
tangi api snapshot --entry .=src/index.ts --output public-api.json
```

Write the `.tg` implementation alongside the original, but do not emit both to the same JavaScript destination. Import the candidate explicitly through a supported integration. Run `tangi api check public-api.json --entry .=src/index.tg` and the same consumer tests before replacing the original. Select the candidate explicitly: checking the unchanged package entry could compare TypeScript to itself. For other public entry points, supply matching `--entry public-path=source-path` mappings to both commands. Declaration compatibility is not behavioral equivalence.

There is no migration command. Review null versus undefined, mutation, exceptions, initialization order and async suspension timing yourself. Keep framework code in TypeScript when its tooling or narrowing belongs there. Don't weaken types or change runtime ordering just to make the new implementation pass. Keep the original package available for rollback.

## Debugging, deployment and recovery

Use `tangi check src` for source diagnostics, then a small consumer test to reproduce runtime behavior. Inspect generated TypeScript or JavaScript without editing it. The [backend debugging steps](/tutorials/backend/#debug-and-deploy) show an inspector command and the exact artifact boundary; Node deployments additionally need an appropriate TypeScript-to-JavaScript build, not a `.tg` runtime loader.
