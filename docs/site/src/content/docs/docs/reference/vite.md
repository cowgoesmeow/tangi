---
title: Vite Plugin
---

`@floeorg/vite-plugin` transforms `.fl` files during development and production builds.

Supports Vite 5–8. Vite 8 uses Oxc to lower generated TypeScript and JSX; earlier supported versions use Vite's esbuild transformer.

## Installation

Install the [local Linux packages](./cli/#local-linux-packages) for the CLI, core and Vite plugin. The plugin prefers the project-local `floe` executable before searching PATH.

Upgrade the plugin, core and CLI together. The plugin reuses a short-lived compiler process for repeated transforms and shares concurrent requests for the same module. It keeps client and server targets separate. Restart Vite after switching compiler versions.

## Configuration

```typescript
// vite.config.ts
import { defineConfig } from "vite"
import floe from "@floeorg/vite-plugin"

export default defineConfig({
  plugins: [floe()],
})
```

### Options

```typescript
floe({
  // Path to the floe binary (default: "floe")
  compiler: "/usr/local/bin/floe",
  // Optional Floe project root, relative to Vite's root (or absolute)
  root: "../",
  // Only needed if more than one target matches a Vite environment
  environments: { client: "web", ssr: "server" },
})
```

By default, the plugin finds the nearest package root starting at Vite's resolved `root`, not the directory where you launched Vite. Set `root` when your Floe project and Vite application have different roots.

With [runtime configuration](./configuration/), the plugin selects a browser target for the client and a non-browser target for SSR. If several match, map the Vite environment name to a Floe environment as above. The mapping cannot make a server-only module available to the client. A shared module still has to check under every declared target, even when Vite requests only one. Use `floe env src/page.fl` to inspect the selection.

## TypeScript Setup

Add `allowArbitraryExtensions` and `rootDirs` to your `tsconfig.json` so TypeScript can resolve `.fl` imports:

```json
{
  "compilerOptions": {
    "allowArbitraryExtensions": true,
    "rootDirs": ["./src", "./.floe/src"]
  }
}
```

If you use path aliases (like `#/` or `@/`), also add `.floe/` lookups to your `paths`:

```json
{
  "compilerOptions": {
    "paths": {
      "#/*": ["./src/*", "./.floe/src/*"],
      "@/*": ["./src/*", "./.floe/src/*"]
    }
  }
}
```

Run `floe build` to generate authoritative `.d.fl.ts` declarations through embedded TSRS in the `.floe/` directory. The plugin's on-demand compilation does not write declarations. `rootDirs` tells TypeScript to treat `src/` and `.floe/src/` as a single merged directory, resolving imports like `import { Header } from "./header.fl"` without generated files in the source tree.

## How It Works

1. Vite resolves explicit `.fl` imports and extensionless imports, preserving its existing extension priority.
2. The plugin uses the CLI's checked Oxc TypeScript/TSX target through `--module-json` and forwards diagnostics, including the source filename, to Vite. Unsupported lowering fails without a legacy fallback.
3. Generated TypeScript is always parsed as TSX and lowered to JavaScript.
4. Vite composes the Floe and JavaScript source maps for development and production.
5. Source files and compiler-reported dependencies are watched; changes invalidate affected Floe modules for HMR.

Compilation is on demand; running `floe watch` separately is not required. Imports with `?raw` or `?url` retain Vite's normal asset behavior.

## With React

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

Floe JSX uses React's automatic runtime, so install `react` in the application. Normal Vite HMR applies to Floe files; React Fast Refresh instrumentation of `.fl` files is not provided by this plugin.

## File Structure

```
my-app/
  src/
    App.fl          # Floe component
    utils.fl        # Floe utilities
    legacy.tsx      # Existing TypeScript (works alongside)
  vite.config.ts
  package.json
```

Floe files and TypeScript files coexist. Adopt incrementally.
