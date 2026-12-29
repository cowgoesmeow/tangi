---
title: Your First Project
---

## Vite + React Setup

Scaffold a React project and add Tangi:

```bash
bun create vite my-app --template react-ts
cd my-app
bun install
bun add -D @tangilang/vite-plugin
```

### Configure Vite

```typescript
// vite.config.ts
import { defineConfig } from "vite"
import react from "@vitejs/plugin-react"
import tangi from "@tangilang/vite-plugin"

export default defineConfig({
  plugins: [
    tangi(),  // must come before React plugin
    react(),
  ],
})
```

### Configure TypeScript

Add `allowArbitraryExtensions` and `rootDirs` to `tsconfig.json` so TypeScript can resolve `.tg` imports:

```json
{
  "compilerOptions": {
    "allowArbitraryExtensions": true,
    "rootDirs": ["./src", "./.tangi/src"]
  }
}
```

### Write a Component

Create `src/Counter.tg`:

```tangi
import { useState } from "react"

export fn Counter(): JSX.Element {
  const (count, setCount) = useState(0)

  <div>
    <p>Count: {count}</p>
    <button onClick={() => setCount(count + 1)}>+1</button>
  </div>
}
```

Import it from your existing TypeScript:

```typescript
// src/App.tsx
import { Counter } from "./Counter.tg"

function App() {
  return <Counter />
}
```

### Run the Dev Server

```bash
bun run dev
```

Vite compiles `.tg` files on the fly. HMR works automatically.

## Native Bun Runtime and Bundler

Use the [local Linux packages](../reference/cli/#local-linux-packages) for the CLI, core and `@tangilang/bun-plugin`. Install the matching tarballs together.

For runtime imports, create `preload.ts`:

```typescript
import { plugin } from "bun"
import tangi from "@tangilang/bun-plugin"

plugin(tangi())
```

Run your application with `bun --preload ./preload.ts src/app.ts`. The preload
registers the plugin before Bun loads your application's imports.

For bundles, use the same plugin with Bun's native build API:

```typescript
import tangi from "@tangilang/bun-plugin"

const result = await Bun.build({
  entrypoints: ["./src/app.ts"],
  outdir: "./dist",
  target: "bun",
  plugins: [tangi()],
})
if (!result.success) throw new AggregateError(result.logs, "Build failed")
```

Use explicit `import { answer } from "./answer.tg"` from JavaScript or TypeScript
at runtime. Bun 1.4.5 bypasses runtime plugin hooks for extensionless requests.
`Bun.build` also supports extensionless imports and prefers native JS/TS siblings.
Inside Tangi, relative imports work with or without the extension.

The nearest `package.json` determines the project root for each Tangi source.
Use `tangi({ root: "/path/to/project", compiler: "/path/to/tangi" })` to override
the root or compiler executable. The plugin prefers the local CLI before PATH.
Compilation errors fail the runtime import or build with compiler diagnostics.

The plugin compiles on each load rather than retaining generated output, so
repeated `Bun.build` calls see source and dependency edits. Runtime modules still
follow Bun's module cache: restart the process to reload an already imported
module. No separate `tangi watch` process is needed.

## Node / Any Runtime (without Vite)

For backend apps, scripts, or non-Vite projects, use `@tangilang/register` to resolve `.tg` imports at runtime, and `tangi watch` to keep compiled output fresh.

### Install

```bash
bun add -D @tangilang/register
```

### Configure TypeScript

Add `rootDirs` to your `tsconfig.json` so TypeScript resolves `.tg` imports through the `.tangi/` output:

```json
{
  "compilerOptions": {
    "allowArbitraryExtensions": true,
    "rootDirs": ["./src", "./.tangi/src"]
  }
}
```

### Add Scripts

```json
{
  "scripts": {
    "dev": "tangi watch src/ & node --import @tangilang/register src/app.ts",
    "build": "tangi build src/"
  }
}
```

The `--import @tangilang/register` flag teaches Node how to resolve `.tg` imports. It redirects them to the compiled `.ts`/`.tsx` output in `.tangi/`. Works with `node` (v22.14+), `tsx`, and any Node-based runtime.

### Development

`tangi watch` recompiles `.tg` files to `.tangi/` on change. Run it alongside your app:

```bash
# Single command (as in the script above)
bun run dev

# Or in separate terminals
tangi watch src/              # Terminal 1
node --import @tangilang/register src/app.ts   # Terminal 2
```

### Production

Run `tangi build` before your build step:

```bash
tangi build src/
# then your normal build
```

### Type Checking

Run the checker without generating output:

```bash
tangi check src/
```
