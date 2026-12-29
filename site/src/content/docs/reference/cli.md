---
title: CLI reference
---

Run `tangi help` to list commands and `tangi help build` for flags. Examples assume an activated [mise installation](/start/).

## Daily commands

For editor integration, `tangi check --diagnostics-json src/` writes one JSON object per source diagnostic to stderr. Look for `"type": "diagnostic"`. Both `line` and the UTF-8 byte `column` start at 1. Check the exit status too: failures outside a source file can still be plain text.

| Command                                                                                                                                                                                                                                                                                                                                                                                                                                        | Purpose                                                     |
| ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------- |
| `tangi fmt --check src/`                                                                                                                                                                                                                                                                                                                                                                                                                       | Check formatting without writing.                           |
| `tangi check src/`                                                                                                                                                                                                                                                                                                                                                                                                                             | Check types without emitting modules.                       |
| `tangi check --fix src/`                                                                                                                                                                                                                                                                                                                                                                                                                       | Apply safe corrections, including unambiguous field typos.  |
| `tangi build src/`                                                                                                                                                                                                                                                                                                                                                                                                                             | Build using the package output settings.                    |
| `tangi build src/ --emit js -o dist`                                                                                                                                                                                                                                                                                                                                                                                                           | Generate deployable ESM.                                    |
| `tangi watch src/`                                                                                                                                                                                                                                                                                                                                                                                                                             | Recompile on edits.                                         |
| `tangi test`                                                                                                                                                                                                                                                                                                                                                                                                                                   | Run generated suites on configured hosts.                   |
| `tangi doctor`                                                                                                                                                                                                                                                                                                                                                                                                                                 | Inspect settings, imports and integrations without writing. |
| `tangi lsp`                                                                                                                                                                                                                                                                                                                                                                                                                                    | Start the language server.                                  |
| When you’re deciding whether to run someone else’s example, start with the compiler. If a promise fails a type check, `tangi explain E005` gives you the rule offline. To inspect what will run, use `tangi preview reading.tg < reading.tg`. It writes TypeScript to the terminal without running the program or replacing your build. The filename tells Tangi where to resolve imports, even when the editor sends different text on stdin. |

Once you trust the code, `tangi run reading.tg -- sample.csv` forwards the filename to the program. It uses an installed Bun by default. Try `tangi run reading.tg --host node -- sample.csv` to check the same input under Node before deploying there. The command returns the program’s exit status.

`tangi fmt` leaves a file unchanged when it cannot parse it or cannot preserve its comments. The skip message identifies the reason and the original file's 1-based line and UTF-8 byte column. Fix a reported syntax error before retrying. For an unsafe comment change, try moving the indicated comment onto its own line. `--check` exits unsuccessfully for skipped files as well as files needing formatting.

On repeat builds, Tangi can skip checking and emitting unchanged, self-contained modules, including projects with a local `tsconfig.json` containing only self-contained compiler options. Source, configuration, resolution candidates and owned output contents are revalidated before reuse; changing or deleting inputs invalidates the relevant result. Changes to a dependency's public types can force importers to rebuild.

Projects with external configuration or declaration inputs still use the normal compiler path: this includes `extends`, project references, explicit root-file lists, path mappings, nonempty `types`, custom `lib`/type roots, installed ambient types or TypeScript libraries, and Tangi environment configuration. Unsupported or malformed options also disable this fast path rather than trusting an incomplete dependency fingerprint.

Use `tangi build --timings=json` to distinguish unchanged-build reuse from changed-source compilation. A cache hit can report zero parse, check, code-generation and emit time, but the command still validates inputs and published outputs. Changed-source builds do not promise incremental TypeScript compilation; keeping a command running is not by itself a guarantee of faster TypeScript emission.

Input errors include the selected path and a suggested correction. Explicit source paths are relative to the invocation directory; omitted paths use the project's `tangi.source` setting or default source directory. If no sources are found, check that selection before changing compiler settings. Discovery excludes hidden directories, `node_modules` and `target`; select a symlink target directly rather than traversing a linked directory inside the source tree.

If TypeScript rejects generated code during a build or test run, the error points back to the original Tangi source when a source-map location is available, and retains the generated TypeScript coordinates in parentheses. Handwritten TypeScript errors keep their own file location. Errors without a usable map keep the generated location rather than guessing a Tangi location.

For example, after changing an SDK version, run `tangi check src/` first. If a call no longer fits, compare the highlighted argument with the installed declaration. For an unsupported tuple shape, [return named fields from a TypeScript adapter](/projects/interop/#keep-absence-and-null-separate). Editing the emitted file only hides the problem until the next build.

To investigate a slow edit, run `tangi build --timings=json` twice without changes, then edit a public return type and build again. The second run measures reuse. The third may need to recheck callers, so compare those timings separately. Keep type libraries that the application needs even if they prevent a cache hit.

## Condition diagnostics

An incompatible `if` or `else if` branch points to the result expression, rather than the whole block. Correct that branch or make the branch results share a type.

Conditions must already be booleans. Preview safe corrections without writing:

```sh
tangi check src/ --fix --dry-run
```

The new automatic edit unquotes `"true"` or `"false"` only when that literal is the entire `if` or `else if` condition. Run `tangi check src/ --fix` to apply checked corrections. A file with remaining errors is left unchanged.

A numeric condition instead gets guidance to compare explicitly, such as `count > 0`. A string variable is not automatically parsed or converted; decide whether you mean a particular value or a nonempty string. Option and Result conditions require an explicit presence or success check. The compiler does not guess these choices, and editor quick fixes use the same rules.

## Project changes

`tangi init` scaffolds a project. `tangi add` integrates tools into an existing one. Preview either with `--dry-run`. Use `tangi migrate` for supported TypeScript modules: it writes a sibling `.tg` candidate. Keep the original until you've checked the candidate and switched its callers. Don't emit both siblings to the same JavaScript path.

Run `tangi migrate src --analyze` to check readiness without writing files. Supported optional data properties keep missing keys absent. Module initializers can call local functions when dependency order preserves constant evaluation. Review foreign and indirect initializer calls manually: catching an exception could change whether the module loads.

A returning guard followed by a final fallback return can become one conditional. Preview it with `tangi migrate input.ts --dry-run`. Keep strict absence checks on nullable generic inputs and multi-statement branches containing `await` in TypeScript when conversion could merge `null` with `undefined` or change when a promise settles.

`tangi migrate` accepts local type-only export lists such as `export type { Reading }`. Keep renamed or mixed exports in a TypeScript facade.

Imported record defaults run in their defining module. If a browser build starts pulling in a server-only dependency, move the default into a shared module or pass the field explicitly. Rebuild both modules and test the browser bundle.

Check which keys survive an object spread. A required `Settable` field initialized with `Unchanged` has its own key with value `undefined`. Defaulted fields still allow omission.

## Public API checks

With Node and TypeScript installed in the consuming project, run `tangi api snapshot --output public-api.json` before migration. Afterwards run `tangi api check public-api.json` to detect removed exports, newly required inputs or incompatible return types. This compares declarations, not runtime behavior. Run your application tests too.

## Compiler service

Ordinary commands work standalone. For repeated checks in a trusted environment, start `tangi serve` and set `TANGI_SERVICE` in the client shell to reuse compiler state. See [runtime configuration](/reference/config/) for target selection.
