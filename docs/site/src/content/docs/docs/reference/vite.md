---
title: Vite Plugin
---

`@tangilang/vite-plugin` transforms `.tg` files during development and production builds.

Supports Vite 5–8. Vite 8 uses Oxc to lower generated TypeScript and JSX; earlier supported versions use Vite's esbuild transformer.

## Installation

Install the [local Linux packages](./cli/#local-linux-packages) for the CLI, core and Vite plugin. The plugin prefers the project-local `tangi` executable before searching PATH.

Upgrade the plugin, core and CLI together. The plugin reuses a short-lived compiler process for repeated transforms and shares concurrent requests for the same module. It keeps client and server targets separate. Restart Vite after switching compiler versions.

## Configuration

```typescript
// vite.config.ts
import { defineConfig } from "vite"
import tangi from "@tangilang/vite-plugin"

export default defineConfig({
  plugins: [tangi()],
})
```

### Options

```typescript
tangi({
  // Path to the tangi binary (default: "tangi")
  compiler: "/usr/local/bin/tangi",
  // Optional Tangi project root, relative to Vite's root (or absolute)
  root: "../",
  // Only needed if more than one target matches a Vite environment
  environments: { client: "web", ssr: "server" },
})
```

By default, the plugin finds the nearest package root starting at Vite's resolved `root`, not the directory where you launched Vite. Set `root` when your Tangi project and Vite application have different roots.

With [runtime configuration](./configuration/), the plugin selects a browser target for the client and a non-browser target for SSR. If several match, map the Vite environment name to a Tangi environment as above. The mapping cannot make a server-only module available to the client. A shared module still has to check under every declared target, even when Vite requests only one. Use `tangi env src/page.tg` to inspect the selection.

## TypeScript Setup

Add `allowArbitraryExtensions` and `rootDirs` to your `tsconfig.json` so TypeScript can resolve `.tg` imports:

```json
{
  "compilerOptions": {
    "allowArbitraryExtensions": true,
    "rootDirs": ["./src", "./.tangi/src"]
  }
}
```

If you use path aliases (like `#/` or `@/`), also add `.tangi/` lookups to your `paths`:

```json
{
  "compilerOptions": {
    "paths": {
      "#/*": ["./src/*", "./.tangi/src/*"],
      "@/*": ["./src/*", "./.tangi/src/*"]
    }
  }
}
```

Run `tangi build` to generate authoritative `.d.tg.ts` declarations through embedded TSRS in the `.tangi/` directory. The plugin's on-demand compilation does not write declarations. `rootDirs` tells TypeScript to treat `src/` and `.tangi/src/` as a single merged directory, resolving imports like `import { Header } from "./header.tg"` without generated files in the source tree.

## How It Works

1. Vite resolves explicit `.tg` imports and extensionless imports, preserving its existing extension priority.
2. The plugin uses the CLI's checked Oxc TypeScript/TSX target through `--module-json` and forwards diagnostics, including the source filename, to Vite. Unsupported lowering fails without a legacy fallback.
3. Generated TypeScript is always parsed as TSX and lowered to JavaScript.
4. Vite composes the Tangi and JavaScript source maps for development and production.
5. Source files and compiler-reported dependencies are watched; changes invalidate affected Tangi modules for HMR.

Compilation is on demand; running `tangi watch` separately is not required. Imports with `?raw` or `?url` retain Vite's normal asset behavior.

## With React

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

Tangi JSX uses React's automatic runtime, so install `react` in the application. Normal Vite HMR applies to Tangi files; React Fast Refresh instrumentation of `.tg` files is not provided by this plugin.

## File Structure

```
my-app/
  src/
    App.tg          # Tangi component
    utils.tg        # Tangi utilities
    legacy.tsx      # Existing TypeScript (works alongside)
  vite.config.ts
  package.json
```

Tangi files and TypeScript files coexist. Adopt incrementally.
