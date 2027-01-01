---
title: TypeScript migration cookbook
description: Compare npm calls, async failure handling, exhaustive matching and consumer tests.
---

Migrate one boundary at a time, not an entire application. Keep TypeScript transports, framework hooks and deployment scripts until each replacement passes the same consumer tests. Start with the [backend starter](https://tangi.cowgoesmoo.org/tutorials/backend/) or [Get started](https://tangi.cowgoesmoo.org/start/).

## npm calls and async failures

Dependencies must be installed in the consuming package so Tangi can read their declarations. All imported calls are direct. This example catches only the operations whose failures should produce a fallback. No TypeScript exception adapter is needed.

Install the pinned npm example dependency:

```sh
bun add --exact nanoid@5.1.6
```

The compiler can report `W_RUNTIME` for Nano ID's runtime dependency graph. Do not suppress it or treat declarations as proof of deployment support: run the consumer in your target runtime and include the installed runtime dependency in the artifact. The example checks the generated and handwritten versions in Bun.

```tangi title="load.tg"
import { readFile } from "node:fs/promises"
import { nanoid } from "nanoid"

export fn tokenSize(): number {
    match Result.try(() => nanoid(8)) {
        Ok(id) -> id |> String.length,
        Err(_) -> 0,
    }
}

export async fn load(path: string): string {
    Result.try(() => readFile(path, "utf8")).await |> Result.unwrapOr("Unavailable")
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

`Result.try` catches invocation throws and promise rejection. Await its Promise before handling the Result. This example deliberately maps read failures to a public message; production services should retain structured internal diagnostics without exposing paths or secrets.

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

The consumer tests both success and rejection with an isolated temporary directory and cleans up even on failure. Swap `#tangi/load` for `./load.ts` to run the same contract against the handwritten TypeScript version. For an npm schema validator, wrap its throwing parse call in `Result.try`, then match `Ok`/`Err`, and add malformed-input tests; declarations alone do not validate external JSON.

## Matching and tests

Compare the exhaustive route match and TypeScript switch in the [backend tutorial](https://tangi.cowgoesmoo.org/tutorials/backend/). For payload-bearing states, use the [checkout state machine](https://tangi.cowgoesmoo.org/tutorials/checkout/). Keep a TypeScript `never` exhaustiveness check when a switch consumes an extensible union. Tangi checks match coverage directly. Neither check proves runtime input is valid: validate incoming data before constructing a domain value.

## Port a boundary manually

There is no `tangi migrate` command in 0.51. Start with a public API snapshot,
write the `.tg` implementation by hand, then compare the explicit candidate:

```sh
tangi api snapshot --entry .=src/index.ts --output public-api.json
tangi check src/index.tg
tangi api check public-api.json --entry .=src/index.tg
```

Select the replacement entry explicitly so the check does not compare the old
TypeScript implementation to itself. For other public subpaths, repeat matching
`--entry` mappings. Keep the original in version control and use existing consumer
tests for runtime behavior. Declaration compatibility is not behavioral equivalence.
Preserve null as present data and None as absence, exception behavior, initialization
order, async suspension, and deployment imports. Do not emit both siblings to the
same JavaScript destination. Keep unsupported framework code in TypeScript.

## Debugging, deployment and recovery

Use `tangi check src` for source diagnostics, then a small consumer test to reproduce runtime behavior. Inspect generated TypeScript or JavaScript without editing it. The [backend debugging steps](https://tangi.cowgoesmoo.org/tutorials/backend/#debug-and-deploy) show an inspector command and the exact artifact boundary; Node deployments additionally need an appropriate TypeScript-to-JavaScript build, not a `.tg` runtime loader.

Keep the previous compiler pin, source revision, dependency lock, package import mappings and deployed artifact. If an upgrade fails, restore that set together. Restart the language server after restoring the compiler and editor configuration. See [installation and version-specific recovery](https://tangi.cowgoesmoo.org/start/#upgrade) and [editor setup](https://tangi.cowgoesmoo.org/projects/editor/). Do not run migration fixes directly on your only copy of older sources.
