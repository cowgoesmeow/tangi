---
title: Your First Project
---

## Vite + React Setup

Scaffold a React project and add Floe:

```bash
bun create vite my-app --template react-ts
cd my-app
bun install
bun add -D @floeorg/vite-plugin
```

### Configure Vite

```typescript
// vite.config.ts
import { defineConfig } from "vite"
import react from "@vitejs/plugin-react"
import floe from "@floeorg/vite-plugin"

export default defineConfig({
  plugins: [
    floe(),  // must come before React plugin
    react(),
  ],
})
```

### Configure TypeScript

Add `allowArbitraryExtensions` and `rootDirs` to `tsconfig.json` so TypeScript can resolve `.fl` imports:

```json
{
  "compilerOptions": {
    "allowArbitraryExtensions": true,
    "rootDirs": ["./src", "./.floe/src"]
  }
}
```

### Write a Component

Create `src/Counter.fl`:

```floe
import { useState } from "react"

export let Counter() -> JSX.Element = {
  let (count, setCount) = useState(0)

  <div>
    <p>Count: {count}</p>
    <button onClick={() -> setCount(count + 1)}>+1</button>
  </div>
}
```

Import it from your existing TypeScript:

```typescript
// src/App.tsx
import { Counter } from "./Counter.fl"

function App() {
  return <Counter />
}
```

### Run the Dev Server

```bash
bun run dev
```

Vite compiles `.fl` files on the fly. HMR works automatically.

## Native Bun Runtime and Bundler

Use the [local Linux packages](../reference/cli/#local-linux-packages) for the CLI, core and `@floeorg/bun-plugin`. Install the matching tarballs together.

For runtime imports, create `preload.ts`:

```typescript
import { plugin } from "bun"
import floe from "@floeorg/bun-plugin"

plugin(floe())
```

Run your application with `bun --preload ./preload.ts src/app.ts`. The preload
registers the plugin before Bun loads your application's imports.

For bundles, use the same plugin with Bun's native build API:

```typescript
import floe from "@floeorg/bun-plugin"

const result = await Bun.build({
  entrypoints: ["./src/app.ts"],
  outdir: "./dist",
  target: "bun",
  plugins: [floe()],
})
if (!result.success) throw new AggregateError(result.logs, "Build failed")
```

Use explicit `import { answer } from "./answer.fl"` from JavaScript or TypeScript
at runtime. Bun 1.4.5 bypasses runtime plugin hooks for extensionless requests.
`Bun.build` also supports extensionless imports and prefers native JS/TS siblings.
Inside Floe, relative imports work with or without the extension.

The nearest `package.json` determines the project root for each Floe source.
Use `floe({ root: "/path/to/project", compiler: "/path/to/floe" })` to override
the root or compiler executable. The plugin prefers the local CLI before PATH.
Compilation errors fail the runtime import or build with compiler diagnostics.

The plugin compiles on each load rather than retaining generated output, so
repeated `Bun.build` calls see source and dependency edits. Runtime modules still
follow Bun's module cache: restart the process to reload an already imported
module. No separate `floe watch` process is needed.

## Node / Any Runtime (without Vite)

For backend apps, scripts, or non-Vite projects, use `@floeorg/register` to resolve `.fl` imports at runtime, and `floe watch` to keep compiled output fresh.

### Install

```bash
bun add -D @floeorg/register
```

### Configure TypeScript

Add `rootDirs` to your `tsconfig.json` so TypeScript resolves `.fl` imports through the `.floe/` output:

```json
{
  "compilerOptions": {
    "allowArbitraryExtensions": true,
    "rootDirs": ["./src", "./.floe/src"]
  }
}
```

### Add Scripts

```json
{
  "scripts": {
    "dev": "floe watch src/ & node --import @floeorg/register src/app.ts",
    "build": "floe build src/"
  }
}
```

The `--import @floeorg/register` flag teaches Node how to resolve `.fl` imports. It redirects them to the compiled `.ts`/`.tsx` output in `.floe/`. Works with `node` (v22.14+), `tsx`, and any Node-based runtime.

### Development

`floe watch` recompiles `.fl` files to `.floe/` on change. Run it alongside your app:

```bash
# Single command (as in the script above)
bun run dev

# Or in separate terminals
floe watch src/              # Terminal 1
node --import @floeorg/register src/app.ts   # Terminal 2
```

### Production

Run `floe build` before your build step:

```bash
floe build src/
# then your normal build
```

### Type Checking

Run the checker without generating output:

```bash
floe check src/
```
