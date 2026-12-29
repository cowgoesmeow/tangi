---
title: TypeScript migration cookbook
description: Compare npm calls, async failure handling, exhaustive matching and consumer tests.
---

Migrate one boundary at a time, not an entire application. Keep TypeScript transports, framework hooks and deployment scripts until each replacement passes the same consumer tests. Start with the [backend starter](https://tangi.cowgoesmoo.org/tutorials/backend/) or [Get started](https://tangi.cowgoesmoo.org/start/).

## npm calls and async failures

Dependencies must be installed in the consuming package so Tangi can read their declarations. Untrusted imports represent thrown errors as `Result`; `import trusted` opts out and lets errors escape. Do not mark an import trusted just to silence an error.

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

For installed npm APIs, handle untrusted calls with `Ok`/`Err` matching as described in [interop](https://tangi.cowgoesmoo.org/projects/interop/#trust-at-the-boundary). Here the local adapter owns failure translation. Save only `src/load.tg` for the domain implementation:

Install the pinned npm example dependency:

```sh
bun add --exact nanoid@5.1.6
```

The compiler can report `W_RUNTIME` for Nano ID's runtime dependency graph. Do not suppress it or treat declarations as proof of deployment support: run the consumer in your target runtime and include the installed runtime dependency in the artifact. The example checks the generated and handwritten versions in Bun.

```tangi title="load.tg"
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
```

The `await` stays inside TypeScript's `try`: returning the promise without awaiting it would not catch a rejection. The local adapter handles async rejection before Tangi receives its value. This example deliberately maps all read failures to a public message; a real service should keep structured internal diagnostics without exposing paths or secrets.

Build with `tangi fmt src/load.tg`, `tangi check src` and `bun run build`. Save this root-level consumer and run `bun main.ts`:

```ts title="main.ts"
import { load, tokenSize } from "#tangi/load";
import { mkdtemp, writeFile, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";

if (tokenSize() !== 8) throw new Error("npm call contract changed");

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

The consumer tests both success and rejection with an isolated temporary directory and cleans up even on failure. Swap `#tangi/load` for `./load.ts` to run the same contract against the handwritten TypeScript version. For an npm schema validator, keep its throwing parse call untrusted, match `Ok`/`Err`, and add malformed-input tests; declarations alone do not validate external JSON.

## Matching and tests

Compare the exhaustive route match and TypeScript switch in the [backend tutorial](https://tangi.cowgoesmoo.org/tutorials/backend/). For payload-bearing states, use the [checkout state machine](https://tangi.cowgoesmoo.org/tutorials/checkout/). Keep a TypeScript `never` exhaustiveness check when a switch consumes an extensible union. Tangi checks match coverage directly. Neither check proves runtime input is valid: validate incoming data before constructing a domain value.

## Preview a migration

For a complete incremental walkthrough, use [Migrate one TypeScript boundary](https://tangi.cowgoesmoo.org/tutorials/migration/). It keeps runnable TypeScript and Tangi implementations in parallel, checks a strict TypeScript caller, distinguishes required undefined properties from omission, explains fixed-tuple conversion in 0.29 and retains a rollback path.

With Node and the consuming project's pinned TypeScript installed, run:

```sh
tangi api snapshot --entry .=src/index.ts --output public-api.json
tangi migrate src --analyze
tangi migrate src --dry-run
```

Review every diagnostic before running `tangi migrate src` to create siblings. Originals are retained; existing siblings are never overwritten. During review import the explicit `.tg` candidate through a supported integration, not an ambiguous extensionless path. Do not emit both siblings to the same JavaScript destination. For this `src/index.ts` entry, run `tangi api check public-api.json --entry .=src/index.tg` and the same consumer tests before replacing the original. Select the candidate explicitly: checking the unchanged package entry could compare TypeScript to itself. For other public entry points, supply the matching `--entry public-path=source-path` mappings to both commands. Declaration compatibility is not behavioral equivalence.

Automatic conversion is conservative: constraints/defaults on generics, default or namespace imports, side-effect imports, re-exports, classes and initialization with foreign calls need manual review. Preserve null as present data and undefined as absence; do not collapse distinct states to make conversion pass. Async nullable rewrites can require manual migration to preserve suspension timing. Keep unsupported framework code in TypeScript.

## Debugging, deployment and recovery

Use `tangi check src` for source diagnostics, then a small consumer test to reproduce runtime behavior. Inspect generated TypeScript or JavaScript without editing it. The [backend debugging steps](https://tangi.cowgoesmoo.org/tutorials/backend/#debug-and-deploy) show an inspector command and the exact artifact boundary; Node deployments additionally need an appropriate TypeScript-to-JavaScript build, not a `.tg` runtime loader.

Keep the previous compiler pin, source revision, dependency lock, package import mappings and deployed artifact. If an upgrade fails, restore that set together. Restart the language server after restoring the compiler and editor configuration. See [installation and version-specific recovery](https://tangi.cowgoesmoo.org/start/#upgrade) and [editor setup](https://tangi.cowgoesmoo.org/projects/editor/). Do not run migration fixes directly on your only copy of older sources.
