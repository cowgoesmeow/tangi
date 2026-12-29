---
title: Build a backend boundary
description: A tested Tangi handler with a TypeScript HTTP adapter and explicit deployment steps.
---

Keep HTTP transport in TypeScript and put a small request decision in Tangi. This starter is deliberately not a production authentication, persistence or rate-limiting system.

## Create the starter

Follow the [pinned installation](/start/), then run `tangi init backend-demo`, `cd backend-demo` and `bun install`. Save only the Tangi implementation as `src/backend.tg`; the TypeScript version is the equivalent alternative.

```tangi title="backend.tg"
export struct Reply { status: number, body: string }

enum Route { Health, Missing, }

fn route(path: string): Route {
    if path == "/health" { Health } else { Missing }
}

export fn respond(method: string, path: string): Reply {
    if method != "GET" {
        Reply { status: 405, body: "Method not allowed" }
    } else {
        match route(path) {
            Health -> Reply { status: 200, body: "ok" },
            Missing -> Reply { status: 404, body: "Not found" },
        }
    }
}
```

```ts title="backend.ts"
export type Reply = { status: number; body: string };
type Route = "health" | "missing";
function route(path: string): Route {
  return path === "/health" ? "health" : "missing";
}
export function respond(method: string, path: string): Reply {
  if (method !== "GET") return { status: 405, body: "Method not allowed" };
  switch (route(path)) {
    case "health":
      return { status: 200, body: "ok" };
    case "missing":
      return { status: 404, body: "Not found" };
  }
}
```

Tangi checks both route cases. Both implementations return plain response data; neither trusts arbitrary JSON as a domain record.

## Exercise the same consumer

Run `tangi fmt src/backend.tg`, `tangi check src` and `bun run build`. Save this root-level `main.ts` and run `bun main.ts`:

```ts title="main.ts"
import { respond } from "#tangi/backend";

for (const [method, path, status, body] of [
  ["GET", "/health", 200, "ok"],
  ["GET", "/missing", 404, "Not found"],
  ["POST", "/health", 405, "Method not allowed"],
] as const) {
  const reply = respond(method, path);
  if (reply.status !== status || reply.body !== body) throw new Error("Response mismatch");
  console.log(`${reply.status} ${reply.body}`);
}
```

```text
200 ok
404 Not found
405 Method not allowed
```

This test checks status and body, including negative cases, not just whether the module loads. The [cookbook](/tutorials/cookbook/) covers async errors at a separate dependency boundary.

## Preserve ordered asynchronous effects

An account confirmation has a different boundary: lookup must finish before saving, and an absent account must not trigger a write. Save this as `src/confirm.tg`:

```tangi title="confirm.tg"
export async fn confirm(
    lookup: () -> Promise<Option<number>>,
    save: (number) -> Promise<Option<string>>,
): Result<string, string> {
    const id = lookup() |> Promise.await |> Option.toResult("missing account")?
    save(id) |> Promise.await |> Option.toResult("expired")
}
```

```ts title="confirm.ts"
export async function confirm(
  lookup: () => Promise<number | undefined>,
  save: (id: number) => Promise<string | undefined>,
): Promise<{ ok: true; value: string } | { ok: false; error: string }> {
  const id = await lookup();
  if (id === undefined) return { ok: false, error: "missing account" };
  const receipt = await save(id);
  return receipt === undefined ? { ok: false, error: "expired" } : { ok: true, value: receipt };
}
```

Rebuild and replace the root `main.ts` with this consumer. Run `bun main.ts` again.

```ts title="main.ts"
import { confirm } from "#tangi/confirm";

for (const id of [undefined, 0]) {
  const result = await confirm(
    async () => id,
    async (value) => "receipt:" + value,
  );
  console.log(result.ok ? result.value : result.error);
}
```

```text
missing account
receipt:0
```

`?` propagates the first domain error before invoking `save`. A present account ID of `0` and a present empty receipt are valid; absence is `undefined`, not a truthiness test. Promise rejection remains rejection: this function does not disguise a database outage as “missing account”. Keep exception handling in the transport adapter if it needs to turn that rejection into HTTP 500. No async propagation syntax is needed beyond `Promise.await` and `?`.

## Serve it

Create `server.ts` at the project root:

```ts title="server.ts"
import { respond } from "#tangi/backend";

Bun.serve({
  port: 3000,
  fetch(request) {
    const reply = respond(request.method, new URL(request.url).pathname);
    return new Response(reply.body, {
      status: reply.status,
      headers: { "content-type": "text/plain; charset=utf-8" },
    });
  },
});
```

Run `bun server.ts`. In another terminal run `curl -i http://localhost:3000/health`, `curl -i http://localhost:3000/missing` and `curl -i -X POST http://localhost:3000/health`; expect 200, 404 and 405 respectively. The transport is Bun-specific; the domain module is ordinary generated JavaScript.

## Debug and deploy

First reproduce a wrong decision with `bun main.ts`. Run `tangi check src` before inspecting emitted output. For a runtime breakpoint use `bun --inspect-brk server.ts` and attach a Bun-compatible debugger; step through the generated handler when source-map support is unavailable. Never hand-edit generated files: change `.tg` and rebuild.

Build in CI with the pinned compiler and `bun install --frozen-lockfile`, then run `bun run build` and `bun main.ts`. Ship `server.ts`, `dist/`, `package.json`, the lockfile and any runtime dependencies together to a host with the pinned Bun runtime. Start with `bun server.ts`; the host needs no Tangi compiler. Preserve package `imports` mappings: copying `dist/` alone does not preserve `#tangi/backend`. Configure the host's listening port, TLS, process supervision and health probe explicitly before exposing it publicly. Do not copy development secrets into the artifact.

For rollback restore the previous application artifact, package mappings, runtime and dependency lock together. Rebuilding old source with a new compiler is not the same artifact. See [version recovery](/start/#upgrade).
