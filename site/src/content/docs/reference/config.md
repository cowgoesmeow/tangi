---
title: Runtime configuration
---

## Select an environment

The runtime profile determines which globals the checker permits. Installing type packages or changing `tsconfig.json` alone does not grant runtime capabilities. Use `floe config init` to start a configuration, or create a `floe.jsonc` like this:

```json
{
  "environments": {
    "client": "browser",
    "server": "node"
  }
}
```

Name browser-only modules `*.client.fl` and Node modules `*.server.fl`. A file without a matching rule is shared. If an `include` pattern and a filename suffix select different environments, resolve the conflict rather than relying on precedence.

## Inspect the effective settings

Run `floe config validate` to check the configuration and `floe config show` to inspect inherited settings. `floe env` explains environment selection. To request a named environment for a build, use `floe build src/ --environment client`.

`floe config init` never overwrites an existing configuration. If both files exist, edit `floe.config.fl` rather than `floe.jsonc`. For a misspelling like `"browesr"`, validation and the editor suggest `"browser"` without rewriting the file.

For a single runtime use a top-level `runtime` instead of `environments`. Available profiles are `es`, `browser`, `node`, `bun` and `worker`. List extra declaration packages or relative `.d.ts` paths under `types`. A relative `extends` path can share a base JSONC file; child arrays replace inherited arrays.

Return to [modules and packages](/projects/modules/).
