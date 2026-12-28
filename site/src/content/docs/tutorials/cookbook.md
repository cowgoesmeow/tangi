---
title: TypeScript migration cookbook
description: Compare npm calls, async failure handling, exhaustive matching and consumer tests.
---

Migrate one boundary at a time, not an entire application. Keep TypeScript transports, framework hooks and deployment scripts until each replacement passes the same consumer tests. Start with the [backend starter](/tutorials/backend/) or [Get started](/start/).

## npm calls and async failures

Dependencies must be installed in the consuming package so Floe can read their declarations. Untrusted imports represent thrown errors as `Result`; `import trusted` opts out and lets errors escape. Do not mark an import trusted just to silence an error.

This complete example uses Node's built-in promise filesystem API (no additional npm dependency). Its overloaded path types exceed the foreign-type budget in 0.25, so keep a narrow typed adapter. Relative TypeScript imports are called directly, unlike untrusted npm imports: catch rejection explicitly in this adapter. Save this as `src/boundary.ts`:

```ts title="boundary.ts"
import { readFile as nodeReadFile } from "node:fs/promises";

export async function readText(path: string): Promise<string> {
  try {
    return await nodeReadFile(path, "utf8");
  } catch {
    return "Unavailable";
  }
}
```

For installed npm APIs, handle untrusted calls with `Ok`/`Err` matching as described in [interop](/projects/interop/#trust-at-the-boundary). Here the local adapter owns failure translation. Save only `src/load.fl` for the domain implementation:

Install the pinned npm example dependency:

```sh
bun add --exact nanoid@5.1.6
```

The compiler can report `W_RUNTIME` for Nano ID's runtime dependency graph. Do not suppress it or treat declarations as proof of deployment support: run the consumer in your target runtime and include the installed runtime dependency in the artifact. The example checks the generated and handwritten versions in Bun.

```floe title="load.fl"
import { readText } from "./boundary.ts"
import { nanoid } from "nanoid"

export fn tokenSize(): number {
    match nanoid(8) {
        Ok(id) -> id |> String.length,
        Err(_) -> 0,
    }
}

export async fn load(path: string): string {
    readText(path) |> await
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

The `await` stays inside TypeScript's `try`: returning the promise without awaiting it would not catch a rejection. The local adapter handles async rejection before Floe receives its value. This example deliberately maps all read failures to a public message; a real service should keep structured internal diagnostics without exposing paths or secrets.

Build with `floe fmt src/load.fl`, `floe check src` and `bun run build`. Save this root-level consumer and run `bun main.ts`:

```ts title="main.ts"
import { load, tokenSize, displayName } from "#floe/load";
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

const dir = await mkdtemp(join(tmpdir(), "floe-load-"));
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

The consumer tests both success and rejection with an isolated temporary directory and cleans up even on failure. Swap `#floe/load` for `./load.ts` to run the same contract against the handwritten TypeScript version. For an npm schema validator, keep its throwing parse call untrusted, match `Ok`/`Err`, and add malformed-input tests; declarations alone do not validate external JSON.

## Matching and tests

Compare the exhaustive route match and TypeScript switch in the [backend tutorial](/tutorials/backend/). For payload-bearing states, use the [checkout state machine](/tutorials/checkout/). Keep a TypeScript `never` exhaustiveness check when a switch consumes an extensible union. Floe checks match coverage directly. Neither check proves runtime input is valid: validate incoming data before constructing a domain value.

## Nullable data is not a patch

A nullable display name may mean “anonymous”, while a missing value means “not
loaded”. The displayName function above preserves both states instead of applying a nullish fallback.

If your application
instead treats null as missing, call `Option.fromNullable` explicitly before
using Option helpers. Use `Option.toNullable` only at a null-only destination.
For PATCH input, choose explicit `Settable<string>`: `Clear` writes null and
`Unchanged` leaves the field alone. Do not feed patch values into Option helpers.

## Preview a migration

With Node and the consuming project's pinned TypeScript installed, run:

```sh
floe api snapshot --entry .=src/index.ts --output public-api.json
floe migrate src --analyze
floe migrate src --dry-run
```

Review every diagnostic before running `floe migrate src` to create siblings. Originals are retained; existing siblings are never overwritten. During review import the explicit `.fl` candidate through a supported integration, not an ambiguous extensionless path. Do not emit both siblings to the same JavaScript destination. For this `src/index.ts` entry, run `floe api check public-api.json --entry .=src/index.fl` and the same consumer tests before replacing the original. Select the candidate explicitly: checking the unchanged package entry could compare TypeScript to itself. For other public entry points, supply the matching `--entry public-path=source-path` mappings to both commands. Declaration compatibility is not behavioral equivalence.

Automatic conversion is conservative: constraints/defaults on generics, default or namespace imports, side-effect imports, re-exports, classes, distinct null versus undefined states and initialization with foreign calls need manual review. Async nullable rewrites can also require manual migration to preserve suspension timing. Do not weaken types or change runtime ordering just to make conversion pass. Keep unsupported framework code in TypeScript.

## Debugging, deployment and recovery

Use `floe check src` for source diagnostics, then a small consumer test to reproduce runtime behavior. Inspect generated TypeScript or JavaScript without editing it. The [backend debugging steps](/tutorials/backend/#debug-and-deploy) show an inspector command and the exact artifact boundary; Node deployments additionally need an appropriate TypeScript-to-JavaScript build, not a `.fl` runtime loader.

Pin 0.27 for the final build and retain the prior compiler pin, source revision, dependency lock, package import mappings and deployed artifact. On a failed upgrade restore that set together. When rolling back to 0.25, disable or uninstall the fork extension and restore your previous editor configuration; there is no 0.25 VSIX. Restart the language server after restoring the compiler and editor configuration. See [installation and version-specific recovery](/start/#upgrade) and [editor setup](/projects/editor/). Do not run migration fixes directly on your only copy of older sources.
