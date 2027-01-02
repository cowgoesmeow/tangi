# Tangi compatibility

## Upgrade and rollback

For 0.53, [replace `#[overload]` with adjacent signatures](https://tangi.cowgoesmoo.org/tutorials/roster/#give-each-screen-the-result-it-asked-for). Give every signature and its single implementation the same visibility. Calls must match a written signature. For [classes with explicit constructors](https://tangi.cowgoesmoo.org/tutorials/dispatch/#keep-the-original-error), replace the old field object with positional arguments in both Tangi and JavaScript callers. Assign fields through `self.field` after `super(...)` in a derived class. Field construction without an explicit constructor is unchanged.

Nested `Option` cannot preserve two different missing states in JavaScript. Use `Option<T | null>` for omission versus an explicit null, or a tagged union if both states need names. Run `tangi check` on the producer, rebuild, then check its callers: a passing source check in 0.52 can now expose an invalid generated TypeScript contract. Roll back the source, compiler, extension and generated package together; do not pair 0.52 callers with a changed constructor ABI.

For 0.51, remove `trusted` from imports. Previously unmarked calls that relied on automatic `Result` wrapping now need explicit `Result.try` at the failure boundary. Review integrations that use `diff`: it returns before/after history. Use `Changes.forward(history)` to replay it. When a separate deployment needs copies of handwritten dependencies, build with `--dependencies emit`; the default preserves their identity instead. Give each Tangi implementation a distinct basename from its TypeScript facade.

The Wavelength rehearsal stages both packages outside the checkout. It checks the public API in both directions, exercises the previous and candidate build layouts and restores the original imports on rollback. Restore sources, dependencies, compiler and generated outputs together.

In 0.50, an exported non-opaque struct adds a callable value and an `Input` type to the TypeScript API. Existing consumers can upgrade without calling them. Once a client uses `Greeting(input)` or `Greeting.Input`, roll that client back with its package and compiler: 0.49 exports only the `Greeting` type.

Tangi 0.39 uses the same language syntax as [Floe 0.38](https://github.com/cowgoesmeow/floe-releases/releases/tag/v0.38.0-privfloe.1), with new project and tool identities. Migrate a clean copy. Keep the original checkout, lockfile, compiler and built application together until the new build passes.

1. Rename source and test files from `.fl` to `.tg`, including `floe.config.fl` → `tangi.config.tg`. Update explicit imports, globs and fixtures. Leave extensionless imports alone.
2. Rename `floe.jsonc` to `tangi.jsonc`, package metadata and export conditions from `floe` to `tangi`, and update TypeScript `rootDirs` and ignore rules to `.tangi/`. Regenerate declarations (`.d.tg.ts`) instead of renaming build products.
3. Switch commands to `tangi`, environment variables to `TANGI_*`, integration imports to `@tangilang/*` and the editor to `cowgoesmoo.tangi`. Use the matching CLI and integration versions. Reinstall dependencies from the new manifests.
4. Run `tangi fmt --check src`, `tangi check src`, `tangi build src` and the application tests from its project directory. Verify consumers against the new output before switching deployments.

To roll back, restore the original checkout, pin, dependencies, editor configuration and build together. Do not mix the two sets of generated files.

## Historical Floe release evidence

The following measurements and hashes belong to the original Floe artifacts, not Tangi builds. Paths refer to their release checkouts.

## What a 1.0 freeze would cover

0.38 compares against [`0.37.0-privfloe.1`](https://github.com/cowgoesmeow/floe-releases/releases/tag/v0.37.0-privfloe.1). The 1.0 rehearsals below are historical; development continues on 0.x. The freeze starts only after the [RC blockers](#rc-blockers) are cleared. Review changes against the last published compiler, even if current examples still build.

The frozen [0.36 package](../tests/compatibility/0.36) is a normal upgrade, not a migration. Check its [entry point snapshot](../tests/compatibility/0.36/api.json) with consumer-installed TypeScript. The control Linux x64 executable has SHA-256 `df2dee2732d4d4defc6e6f612105697b7683835f5140a2d13de6928dc2647f26`. The published VSIX is 0.37.1. Verify both before running editor upgrades.

| Surface | Keep compatible | Outside the promise |
|---|---|---|
| [Language](../docs/site/src/content/docs/docs/reference/semantics.md) | Accepted source, inference at public boundaries, matching, argument evaluation, failure propagation, module visibility and standard library behavior | Internal AST, optimization strategy, generated local names |
| [CLI](../docs/site/src/content/docs/docs/reference/cli.md) | Documented commands, flags, success/failure status, JSON field names and types, output ownership and preservation of the last successful build on type errors | Human diagnostic wording and timing values |
| [Configuration](../docs/site/src/content/docs/docs/reference/configuration.md) | Package discovery, CLI overrides, project-relative paths, runtime selection, precedence of `floe.config.fl` over `floe.jsonc` | Cache contents, service wire protocol and editor scheduling |
| JavaScript | ESM paths and exports, relative imports, record keys, tagged layouts, `None` as `undefined`, side effects and evaluation order | Formatting, declaration order and source map bytes |
| TypeScript | Usable declaration entry points, assignability of inputs and outputs, generics, optionality and narrowing | Textually identical declarations or private helpers |
| [Generated helpers](../docs/site/src/content/docs/docs/reference/configuration.md#generated-interop-helpers) | Opt-in `./helpers` ESM and types, no root re-export, Result and variant narrowing, exhaustive handlers, undefined-only absence preserving null, `false`, `0` and `\"\"` | Validation of arbitrary JSON or treating `Settable` as `Option` |

### Compatibility decisions

Before accepting a change, build the same consumer with both compilers. A source break, changed evaluation order, runtime layout change or narrower public input blocks the freeze. Adding a variant can break an exhaustive consumer even if all existing payloads are unchanged. Keep new optional fields omittable and check with exact optional property types. New CLI JSON fields are additive; consumers should ignore unknown fields. Retain the old fixture when adding coverage.

The [0.27 client](../tests/compatibility/0.27/consumer.mts) runs the earlier consumer too. It checks tagged narrowing and exhaustiveness, `Result` payloads and null-only conversion of absent and falsy values. On older releases run only the earlier client. For 0.27 and RC1 all three helpers (`Variant`, `assertNever`, `toNullable`) are shared and must survive the reverse API check.

For each change, record whether existing valid source still checks, emitted values and effects still agree, and strict callers still compile. Treat an intentional rejection of invalid input separately: keep a negative regression and explain the correction. A dependency on new syntax or a new export requires rolling the consumer back with its compiler. No change to the standard library, layout or configuration defaults is implicit in a major version number.

The [0.13 client](../tests/compatibility/0.13/consumer.mts) consumes the frozen 0.12 library through its package exports. Run `node scripts/verify-contracts.mjs /absolute/candidate/floe /absolute/previous/floe` on Linux. It keeps the same project and caches through install, upgrade and rollback, checks the public API in both directions and compiles the strict client each time. Each stage changes and restores an implementation without changing the source length or public API, checks successful and failed timing reports, compares every published file after a broken edit, runs the client with Bun, repairs the source and reruns it with Node. The single-binary form checks one stage during `bun run verify`. CLI helper tests also cover opt-out, collisions and variant exhaustiveness.

## 0.38 candidate — staged artifacts

Compiler source `641a5b0d79b5`, editor pins `037f6e88ce3e`. The release matrix checked the archive allowlist, extracted compiler identities and bundled VSIX installer pins. The extracted x64 compiler passed the cache acceptance and tamper-rejection exercise.

| Asset | SHA-256 |
|---|---|
| floe-linux-arm64.tar.gz | `422a5eb59b383051198fe6386af6f28cb00da48d939cf8afd29b0e044853753f` |
| floe-linux-x64.tar.gz | `d3658340aab92859cbb2e3e936a305a3e04453060792b23b3c4fabedc39d0fc0` |
| floe-vscode-0.38.0-privfloe.1.vsix | `536fb3f94fc5fbef1f834277fb72f9497ca272f3ebf6692146c3f2a1f087aff0` |
| floe-windows-x64.zip | `b43a176d52bd705009e901b3dab479b49a1ab44bc1a87132dae367cf6f1b0bc3` |

- Staged Linux x64 and native ARM64: 0.37 install → 0.38 upgrade → 0.37 rollback, preserving the last good output across errors and repair. Kiri additionally exercised ARM64 and Windows x64 under emulation. The frozen 0.36 declarations, API snapshot and Node/Bun consumers passed all three stages on all three targets. Native Windows remains [#439](https://github.com/cowgoesmeow/privfloe/issues/439).
- VS Code: packaged 0.38.1 clean profile and 0.37.1 → 0.38.1 → 0.37.1, with diagnostics, completion, formatting and restart. Isolated Neovim startup, parser, task commands, reinstall, upgrade and rollback passed.
- Disposable floe-test: 24 integration tests (100 assertions), three checkout cases and the real editor probe. Wavelength: install, upgrade, mixed and rollback. Existing and fresh React/TanStack projects exercised refresh, recovery and dependency changes. Real packages passed strict TypeScript 5.9/6/7 consumers. Production-owner evidence remains [#440](https://github.com/cowgoesmeow/privfloe/issues/440).
- This is staged evidence. Test published GitHub and Open VSX downloads separately after promotion.

## 0.36 nominal data and package visibility

This is a source migration. Save a clean 0.35 checkout, its lockfile and editor before upgrading. Run `floe migrate` with the 0.35 syntax migration described in the [language guide](../site/src/content/docs/language/data.md), inspect the diff, and resolve ambiguous calls manually. Test each package from both sides of its public entry point: use `internal` for package-only helpers, and export only the methods the consumer needs. Rebuild JavaScript and declarations together. Test the consumer against those artifacts before switching its pin.

For rollback, restore the original sources, lockfile, compiler and editor together. Reinstall the 0.35 Neovim integration with that compiler, rebuild and rerun the same consumer checks. Do not mix migrated source with a 0.35 compiler.

## 0.35 absence and migration contract

Only undefined denotes None. Erase Some to its payload: null, false, zero, NaN and empty text remain present. A required TypeScript T | null stays nullable, T | undefined reads as Option<T>, and T | null | undefined as Option<T | null>. This rule applies inside promises, callback results and collection elements. A required key still has to exist when it holds undefined. Preserve the difference between an omitted trailing argument, a skipped position and an explicit value.

Use Option.fromNullable to deliberately collapse a nullable value and Option.toNullable at a null-only destination. Neither direction recovers a previously lost distinction. Explicit Settable still uses Clear for null and Unchanged for no change. Do not equate every nullable read with a patch. Reject a payload that could itself erase to undefined rather than returning a different value. Keep the distinction between presence in a container and the value returned by reading it; use membership when the storage shape is ambiguous.

Do not use a truthiness test for presence. Coalescing and optional chaining are valid only when null is excluded and effects, including eager fallback evaluation, are preserved. Store a computed operand once, in evaluation order. Do not move a read across a guard, callback, suspension, default, getter or exception boundary.

Upgrade the package, its helper subpath, declarations and caller together. Audit explicit null inputs, old null-as-absence tests and clear operations. Check packed callers with strict optional properties and unchecked indexed access. Regenerate API snapshots only after reviewing the individual type changes. For rollback restore the 0.34 compiler, package, helpers, application, lockfile and previous snapshot together.

### 0.35 qualification

The frozen client, helper subpath and restored 0.34 deployment passed the package and compiler rollback checks. The public API comparison detected the intended change from `string | null | undefined` to `string | undefined` for an ordinary Option parameter. Strict consumers ran on TypeScript 5.9, 6 and 7. The five generated-output examples ran in Node, Bun and Chromium.

A downstream consumer still passing database nulls produced eight TypeScript errors on upgrade. For a null-only public API, adapt at the call site (`value ?? undefined` on input, `result ?? null` on output). Where a record accepts both forms, use `Option<T | null>` and handle the present null explicitly. After migration, 291 core tests and the consumer's declaration, Node and Bun checks passed. Rolling back that migration also requires restoring the consumer source; 0.34 cannot parse the new nullable syntax.

## 0.34 upgrade and rollback

Recheck consumers of closed record intersections: passing only one side was invalid TypeScript even when the previous compiler accepted it. Pure string indexes now support checked `Record.get`. Rest arguments retain their supplied positions during conversion. No package layout or configuration change is needed.

Use the [boundary matrix](../site/src/content/docs/projects/interop.md#what-crosses-directly) to choose between direct forwarding and an adapter. Test the packed replacement with the same strict TypeScript caller and runtime inputs. Restore the original package, compiler, extension, lockfile and deployment artifact together. Run `FLOE=/absolute/candidate bun run experiments/terminal-width/qualify.ts` for an implementation swap and reversal, and the frozen consumer above for compiler rollback.

## 0.33 upgrade and rollback

Run `floe check` before rebuilding. Previously accepted constructor arms on an unrelated concrete subject now fail even before a catch-all. Match the original union or replace the arm with a pattern for its payload. The [semantic evidence](TASKS.md#candidate-evidence) distinguishes invalid patterns from branches that are merely shadowed.

Rebuild TypeScript and JavaScript outputs, including declarations. Check consumers of inferred optional properties: an imported `enabled?: boolean | undefined` retains its boolean payload even alongside a `Record` lookup. Overlapping boolean arms no longer cause TS2367 in strict consumers. No layout or runtime representation migration is required.

Keep the 0.32 compiler, editor, lockfile and previous application artifact together. Restore those artifacts before switching back to the old pin and restarting the server. Re-run the same downstream checks; do not combine restored declarations with new bodies.

## 0.32 upgrade and rollback

Run the playground's frozen install and `bun run test` in a clean copy with the candidate first on `PATH`. Exclude `.jj`, `.git`, mise pins, local dependencies, caches, secrets and built outputs. This exercises both directions of TypeScript interop and both HTTP applications without changing the live project.

Run `scripts/verify-wavelength.sh "$HOME/hobby/wavelength-floe" /absolute/previous/floe /absolute/candidate/floe`. The disposable copy exercises the original generator, then generates all modules with `floe build src/floe --root-dir src/floe --emit ts --out-dir src/generated`. Compare declarations, the strict external client, Node and Bun behavior, and the original generator after rollback. This is a package rehearsal, not a production deployment.

Restore `--root-dir` on older compilers that do not read `floe.rootDir`. Existing layouts without this option are unchanged. Numeric ranges on incompatible subjects are an intentional rejection. Rebuild helpers to pick up `isNone` narrowing for unknown values.

`floe api check` reports the corrected `isNone` predicate as incompatible with the 0.31 declaration. The upgrade rehearsal checks the precise change from `Extract<T, null | undefined>` to `T & (null | undefined)` and compares the remaining API in both directions. Review callers that assumed the true branch was unreachable, regenerate helpers, then refresh your API snapshot. Rollback restores the original declaration and snapshot.

## 0.31 upgrade and rollback

- Keep the 0.30 compiler, VSIX, project pin and lockfile. Run `floe check` before rebuilding. Replace non-boolean guards with explicit comparisons, match a tuple of the correct arity, and map incompatible collected errors to one shared type.
- Check side effects in the last expression of a `collect` block. An independent fallible tail can now run after earlier failures and add its error. Keep success-only side effects outside collection. Rebuild JavaScript and declarations together.
- To roll back, restore the 0.30 project files and compiler, rebuild and reinstall the previous VSIX. For a managed Neovim installation run `floe install-neovim` with the previous CLI, restart and verify `:FloeInfo`.

## 0.29 upgrade and rollback

- Keep the 0.28 pin and the original lockfile. Rebuild generated modules and declarations together. At TypeScript boundaries, check tuple length and order as well as `Array.isArray`. A required `field: undefined` still requires a key; use a typed TypeScript wrapper when an omitted optional field would change the contract.
- `Result.collect` returns all successes or every failure in input order. `Array.partitionMap` keeps both groups in encounter order. Neither changes the existing tag layout. Remove uses of the new helpers before compiling the same source with 0.28.
- Use one editor integration at a time. Check `:FloeInfo` and `:checkhealth floe` after restarting Neovim. To return to a manual setup, run the **0.29** `floe uninstall-neovim` before restoring the 0.28 compiler and previous editor files. The 0.28 CLI predates this installer. VS Code users can reinstall the previous VSIX and select the corresponding compiler.
- Mixed-project navigation needs Node and a trusted project-local TypeScript installation. Save changes and rebuild before navigating to generated code. The [migration tutorial](../site/src/content/docs/tutorials/migration.md) exercises the two implementations side by side.

## RC1 compatibility decisions

The 0.27 source syntax, runtime tags, helper subpath and configuration defaults remain the target. No syntax migration is planned. Recheck callers after rebuilding producers: a tuple in an inferred array now keeps its arity instead of widening to a homogeneous array. A callback can omit trailing arguments, but a known `boolean` return can no longer satisfy a `number` result via a missing index parameter. A bare `Map` still has unknown entries; reading its size does not narrow them.

The dependency matrix checks real declarations and extracted package consumers with TypeScript 5.9, 6 and 7. It uses `skipLibCheck` for dependency internals, not for the calling code. Floe models absence as `undefined`; convert explicitly at null-only boundaries. The [interop guide](../docs/site/src/content/docs/docs/guide/typescript-interop.md) describes the limits.

The Linux Neovim configuration uses separate package roots and disables dynamic file watching. Without watchers, edit or reopen the importer after a dependency changes. VS Code watches saved dependency edits. Restore the matching compiler, extension and built application together on rollback.

## 0.27 support matrix

| Project | Supported path | Boundary |
|---|---|---|
| ESM app on Node or Bun | Standalone starter or `floe add imports` in a module package, then `floe build` | Ship the manifest and JS tree together. No CommonJS output or runtime compiler. |
| Mixed Floe and TypeScript workspace | Local `#floe/*` imports inside each package, public exports across packages, strict NodeNext callers | Check linked sources during development; build producers and install packed artifacts for deployment. |
| React 19 and TanStack | Vite adapters and source imports with TS declarations | Framework owns JSX, routing and refresh; don't switch the starter to JS aliases. |
| Compiler distribution | Pinned mise archives for Linux x64 and ARM64 glibc, Windows x64 | ARM64 and Windows guest checks are not native host validation. No current macOS archive. |

## Historical upgrade and rollback

For 0.26 → 0.27, keep the old pin, lockfile, package manifest and deployable tree as one rollback unit. Run `bun run verify:compatibility` after `bun run dist:matrix`. The native Linux drill uses both checksummed mise installs. It checks API snapshots, runs a starter's tests, rejects a bad build, switches Node and Bun back to the saved application before rebuilding, then reproduces it with the original pin and lockfile. Run `bun run verify:adoption` separately for the mixed workspace, packed library and external TypeScript callers.

Verify the 0.27 VSIX against the release checksums. On rollback, restore the matching 0.26 editor and CLI. Disable the old `cowgoesmeow.privfloe` extension before installing `cowgoesmoo.floe` or vice versa. Only after publication, check public downloads and run the [native installation drill](#native-windows-handoff) on each available host. Local mise archive checks do not test GitHub asset selection.

From 0.24, keep existing build scripts until the new compiler and real callers pass. Package aliases are opt-in for existing projects. Preview the [package changes](../docs/site/src/content/docs/docs/reference/configuration.md#package-imports-and-deployment) from the member directory. If rolling back, restore its manifest and scripts with the pin: 0.24 has no `add imports` command. A rollback drill should exercise the restored artifact before any rebuild.

For the 0.22 syntax change, preview with `floe check src --fix --dry-run`, then apply `floe check src --fix` on a clean branch. Review local bindings for intentional reassignment. Roll back the source changes with the compiler pin: 0.21 cannot parse `fn` or `=>` closures.

Keep the previous binary pin, package lock, API snapshot and deployable output together. Before changing the pin, run `floe api snapshot --output public-api.json` for each public package. Check the same sources with the candidate, rebuild into a fresh output directory and run `floe api check public-api.json`. Typecheck actual callers and exercise runtime behavior separately: declarations cannot tell whether a key was omitted or whether a function ran twice. If a contract fails, restore the previous application and toolchain together. Do not mix generated trees or reuse caches from another compiler version.

## Release evidence

### RC2 rehearsal

Candidate `1.0.0-privfloe.2` ([#474](https://github.com/cowgoesmeow/privfloe/pull/474)), compiler `37c10187c303`, packaging `48753477c3d0`. Control: published RC1. See [measurements and remaining stretch targets](BASELINE.md#rc2-qualification).

- Production Clippy and `bun run verify` passed, including 524 selected Rust cases, emitted TypeScript, Neovim parser and browser checks. The complementary run passed 2,563 compiler/editor/doc/WASM cases and seven installed-package checks. All 597 LSP integration tests passed. Repository-wide formatting and test-target lint still have pre-existing failures; production lint is the narrower check.
- TypeScript 5.9, 6 and 7 consumer checks, migration fixtures, plugin integrations, the three example builds and new/existing React and TanStack projects passed. The site built 18 pages; 20 guide and four homepage cases passed. Review caught nullable rest, optional omission, tuple demand, JSX diagnostic location and missing sibling completion cases before promotion.
- Staged install → upgrade → rollback passed on Linux x64, Linux ARM64 via QEMU and Windows x64 via Wine. Declaration consumers, package APIs, helpers, failed-build recovery and source-free Node/Bun deployments passed. Restoring the pin and lockfile reproduced the original deployment. The disposable Wavelength copy passed 291 unit tests at each step plus its typed consumer.
- The packaged `cowgoesmoo.floe` extension passed clean-profile and same-profile `1.0.1` → `1.0.101` smoke checks: diagnostics, completion, formatting and restart. All three archive and executable pairs matched the installer pins. The extension ships the language client's shutdown helper rather than referring to the build machine.

Still open: [fixed tuples of objects with optional fields](https://github.com/cowgoesmeow/privfloe/issues/496) and [required undefined alongside optional fields](https://github.com/cowgoesmeow/privfloe/issues/497) also reproduce on RC1. Keep [native platform evidence](https://github.com/cowgoesmeow/privfloe/issues/439) and [authorized production rollback](https://github.com/cowgoesmeow/privfloe/issues/440) separate. These checks cover staged assets, not published RC2 downloads or live production.

### RC1 rehearsal

Control `0.27.0-privfloe.2` → `1.0.0-privfloe.1` (compiler `467dcf12195a`) → control. The Linux x64 CLI from a tracked-source rebuild matched the staged executable byte for byte. `bun run verify:compatibility` passed the package API checks in both directions, strict consumers, same-size edits, invalid builds and recovery, generated helpers and deployment without sources on Node and Bun.

| Environment | Result |
|---|---|
| Linux x64, glibc 2.39, mise 2026.12.10 | Native install, upgrade and rollback passed. |
| Linux ARM64, glibc 2.43, mise 2026.12.16 | Native checksummed installation, failed edit, recovery and rollback passed on a separate ARM host. QEMU also passed. |
| Windows x64 | Wine exercised version-pinned mise installs, compilation and rollback. Linux ran TypeScript, Node and Bun against the generated output. Wine warned about mise alias links. Native Windows remains unverified. |
| VS Code, Linux x64 | Installed `cowgoesmoo.floe` 0.27.101 → 1.0.1 → 0.27.101 in one profile. Verified completions, diagnostics, formatting and restart, including mixed-package navigation, rename and auto-import on the candidate. |
| Neovim, Linux x64 | Both package clients reattached after restart. Checked the visible completion menu, cross-package definition and rename edits, TypeScript import edits, and diagnostics after breaking and repairing an import. |

`bash scripts/verify-wavelength.sh "$HOME/hobby/wavelength-floe" PREVIOUS_CLI CANDIDATE_CLI` exercised a disposable consumer copy. Each stage passed 291 unit tests, the core build and typecheck, Node/Bun checks and the testcore consumer. Declarations matched and rollback restored the prior output. No production traffic was exercised. The mixed playground separately passed 18 application tests and the Floe checkout test.

Do not treat this as authorization for a freeze or publication. Native Windows, a separately authorized production upgrade with verified requests and rollback, and post-publication download checks remain outstanding.

### 0.27 candidate

Qualified `3c5603971a96` against published `0.26.0-privfloe.1` on Linux x64. See [measurements](BASELINE.md#027-qualification).

- **Compiler and editors.** `bun run verify` passed (144 interop and 311 other CLI tests), as did 576 LSP cases, 60 real-package and snapshot tests including ignored cases, production Clippy and the documentation parser. The broader core and Map run passed 2,125 tests with 14 skipped. Three failures also reproduced without the compiler changes: the missing-await hint, captured callback diagnostics and a virtual-source snapshot expecting `string` instead of `"ok"`. All-target Clippy still reports test-code debt.
- **Consumers.** The Node and Bun napi-rs probes passed with installed and relative loaders, including missing and corrupt native binaries. The separate state-lookup fixture exercised typed Maps, a literal fallback and `toNullable` under strict TypeScript and both runtimes. This was not a Wavelength checkout test. Package, tooling, backend, migration, terminal-width and adoption checks passed, as did builds of all three example apps. Verified the TanStack starter and interop page in Chromium. The site passed build, check, 18 guide and four homepage examples.
- **Distribution.** All three archives matched the separate publisher-layout build byte for byte. Verified checksums, local mise install, upgrade and rollback on Linux x64, plus Linux ARM64 under QEMU and Windows x64 under Wine. The frozen client retained every shared export and restored the exact original API. Restore the consumer too: a caller using the new `toNullable` helper needs the new compiler. The previous application ran without sources or compiler before the old pin and lockfile reproduced it.
- **VS Code.** The actual published 0.26.1 VSIX, 0.27.1 candidate and restored 0.26.1 passed completion, diagnostics, formatting and restart with their matching CLIs. Switch extension IDs rather than running both. The archive gate rejected stale installer pins before packaging was accepted. Native Windows and ARM64 hosts, public downloads and deployed-site checks remain separate.

### 0.26 candidate

Qualified compiler `cee4b46bd89e` (`0.26.0-privfloe.1`) against published `0.25.0-privfloe.1` on Linux x64 with Rust 1.100.1, Bun 1.4.5, Node 22.23.5 and mise 2026.12.10. Started the rehearsal with empty dependency and target caches and rebuilt the final archives after the reviewed lint and watch changes. See [measurements](BASELINE.md#026-qualification).

- **Language and editor.** `bun run verify` passed, including 135 interop and 306 CLI tests. The LSP pytest suite passed 565 tests. Workspace library and binary Clippy, strict declaration tests, `verify:packages` (TS 5.9, 6 and 7), `verify:tools`, `verify:backends` and `verify:migration` passed. For partial generic calls, annotate the result or supply all type arguments when the remaining types cannot be inferred. Strict TS callers cannot assume partial type argument inference.
- **Applications.** `verify:adoption` and browser refresh checks passed for React and TanStack. The website passed `bun run examples` (17 guide and three homepage examples), `check` and `build` (17 pages). In Wavelength, each of baseline, candidate and rollback passed 37 core and 28 backend tests, both typechecks, scoped lint, and Node and Bun consumers. Rollback reproduced the original generated hashes. No production services were exercised.
- **Distribution.** `dist:matrix`, `verify:release-assets` and `verify:compatibility` passed for Linux x64 natively and Linux arm64 and Windows x64 under Kiri with QEMU and Wine respectively. Each CLI passed install, upgrade and rollback; the offline deployment ran without compiler or dependencies. Wine also passed concurrent publication, invalid input and repair. For Windows maps, the final JS directive points to the external map: same-drive sources used `../src/step.fl`, cross-drive sources used `floe:///src/step.fl` with embedded content. Reading the first, intermediate inline directive instead gives a stale path. Use Node with `--enable-source-maps` or the [Bun remapping instructions](../docs/site/src/content/docs/docs/reference/cli.md). Guest tests do not establish native OS behavior.
- **VSIX.** An isolated mise install of the checksummed local archive matched the extracted CLI byte for byte. `verify:vsix` passed with VS Code 1.110.0, including diagnostics, completion, formatting and restart. Version 0.26.1 was tested in a clean profile and over a simulated 0.25.1 package; 0.25 never shipped a fork VSIX. Remove the extension to return to the previous setup.
- **Recovery.** `FLOE_RECOVERY_ROUNDS=300 FLOE=/path/to/floe bun scripts/recovery-session.ts` passed. Under concurrent qualification load, 600 LSP updates took 0.25/1.35 ms median/p95; 300 watch failure, repair and clean comparison cycles took 196.66/250.65 ms. Peak RSS by successive 100-round windows was 15.10/15.16/15.17 MiB for LSP and 117.12/122.77/121.32 MiB for watch. A Linux SIGKILL during publication left a recoverable journal; the next build protected a handwritten change and recovered after the conflict was resolved.

Public downloads, the GitHub-backed mise pin, live instructions and post-publication installation still require release approval and publication.

### 0.26 early consumer rehearsal

The authorized `wavelength-floe` workspace migrated password-recovery validation
and lookup → payload → dispatch sequencing to Floe, using the unchanged pinned
`0.25.0-privfloe.1`. Schema validation, context/service implementations and
`InvalidData` construction remain TypeScript. Five typed callbacks preserve
nullable users, payload/response identity and native rejection identity without
copying domain models. Invalid email still fails before context access; missing
accounts still reach the existing non-disclosing dispatch policy.

On the pinned compiler, 31 policy tests passed (156 assertions), including 30
original-policy comparisons and a deferred lookup. Nine tests exercised the
actual workflow; with the existing access and auth-service tests, 23 tests passed
(95 assertions). Both package typechecks and changed-file type-aware lint passed.
Node and Bun consumed the built public export. Restoring the original TypeScript
workflow body passed the same nine caller tests plus 11 auth-service tests before
the migration was restored. Frozen test inputs remained unchanged; database
persistence, external delivery and production rollout were not exercised.

| Cost | Local pinned-compiler observation |
|---|---|
| Annotations / adapter | 18 Floe lines; six parameter and one return annotations, four generic parameters. Twelve-line TS call boundary plus one import; no new caller type annotations, casts, dependencies or model-shape adapters. |
| Build | Single-policy emit including mise: 0.11 s; core generation/package build: 1.36 s (bundler reported 118 ms). |
| Artifact | New package JS 374 B, declaration 330 B. Matched standalone minification: TS oracle 177 B / 155 B gzip; Floe 194 B / 165 B gzip. |
| Runtime | Five alternating samples of 2,000 in-memory calls after warmup: median TS/Floe 0.228/0.355 ms on Bun 1.5.0 and 0.303/0.447 ms on Node 26.15.1. Includes identity assertions; noisy microbenchmark, not network latency or a performance threshold. |

Early friction: backend callers resolve built core exports, so generating source
alone leaves a stale package and fails import resolution; rebuild core before
checking real callers. Generated async branching adds an IIFE and suspension;
ordering and rejection are covered, not exact microtask equivalence. No compiler
blocker was found, so no private source or synthetic compiler regression was
copied here. The candidate must rerun the consumer's focused recovery tests,
typechecks and `tests/consumer/password-recovery.ts` against freshly rebuilt
artifacts. The measurement script builds both standalone sizes from current
sources in a fresh temporary directory and removes it; no measurement cache
is required. Restore/rebuild with the pin afterward. This is adopted-consumer evidence
for 0.25, not candidate qualification, a pin change or production signoff.

### 0.25 candidate

The three archives passed install → upgrade from 0.24 → rollback, including declarations and Node/Bun consumers. Linux x64 ran natively; Kiri ran Linux ARM64 under QEMU and Windows x64 under Wine. These are guest checks, not native ARM or Windows signoff. React and TanStack refresh and recovery ran in Chromium. A packed mixed-language workspace exercised public exports and strict callers outside the source tree.

A 0.24 starter built with its original package script, then used `floe add imports` and the candidate's default build. A type error preserved the previous output. Node and Bun ran the previous, upgraded and restored deployments with an empty PATH and no source tree. Restoring the old manifest and build options reproduced the previous deployable files. A separate forced termination during publication recovered after a conflicting handwritten edit was moved aside. Concurrent Windows builds, a rejected edit and a subsequent clean build passed under Wine.

### 0.25 consumer rehearsal

In the existing `wavelength-floe` workspace, search activity recording now uses
`packages/core/src/floe/search-activity.fl` for the activity model, volunteer-role
acceptance, business-profile classification, action selection, location/context
projection and history-before-action sequencing. This is separate from the
confirmation and PIPL migrations. Nest injection, authentication, query decoding,
filter permissions, search execution, transactions and service calls remain
TypeScript. A small TypeScript primitive adapts native decimal `parseInt` into an
optional number; Floe decides whether that result enables volunteer activity.
The existing non-user-initiated path still skips activity without another await.

Published `0.24.0-privfloe.1` generated and built the core package without changing
the toolchain pin. The previous TypeScript policy and the Floe policy agreed on
448 role/business/location combinations, including absent/null values, empty
strings, zero, signed and whitespace-prefixed roles, numeric prefixes, invalid
roles and false-like business flags. Six additional total/query cases preserve
verbatim text and JavaScript numeric string conversion. Six core tests passed
(463 assertions), including deferred filter reads, identical history rejection,
action failure and a fire-and-forget action callback. Five tests exercised the
actual `SearchWorkflows.getResult` consumer (12 assertions): success, non-user
searches, search failure, history failure and missing authentication. Both core
and backend typechecks passed, as did warning-free type-aware lint on the changed
files. Node consumed the emitted public domain exports and independently passed
all 448 combinations, deferred-history ordering and rejection identity.

Rebuilding with the candidate archive passed the same six core and five workflow tests, the broader 87-test consumer suite and three additional workflow checks. Restoring the pinned compiler reproduced the original generated output. The pin stayed on 0.24. This was a local rehearsal with isolated search and transaction boundaries, not a production rollout or a test of exact Promise scheduling.

Known limits: [unannotated parameters](https://github.com/cowgoesmeow/privfloe/issues/361) and [generic tagged unions in foreign-call probes](https://github.com/cowgoesmeow/privfloe/issues/367) can still fail checking. Both also reproduce on 0.24.

### 0.24 candidate

The archives from `1145f65ca8ef` passed checksums and all nine isolated mise install, upgrade from 0.23 and rollback stages with strict declarations and Node/Bun consumers. Linux x64 ran natively; Kiri ran ARM64 under QEMU and Windows x64 under Wine. Native ARM64 and Windows remain unverified. The packaged CLI built fresh and existing React and TanStack apps. Chromium checks covered publishing, hot updates, state retention, reset and recovery.

The first reverse API comparison correctly reported that 0.23 lacks `Variant` and `assertNever`. Roll back the consumer together with the compiler if using those additions. The contract check now compares every shared export in both directions and requires an exact match to the original snapshot after rollback. Known inference limits: [generic ADT constructors](https://github.com/cowgoesmeow/privfloe/issues/335) and [modern Error.cause](https://github.com/cowgoesmeow/privfloe/issues/338).

### 0.24 consumer rehearsal

Wavelength’s email confirmation workflow uses Floe to reject unusable links, enforce the seven-day limit and sequence asynchronous updates. TypeScript retains schema validation, database transactions, date conversion and service calls. An absent request and a missing user produce different messages. A rejected operation propagates without running later writes. An already-confirmed but active request remains eligible at exactly seven days, matching the existing behavior.

The 0.23 and packaged 0.24 builds produced 29 byte-identical declaration files. Both passed 87 core tests, three workflow tests, both typechecks and Bun/Node consumer checks. A separate 0.23 source API snapshot failed on existing ambient TZ declarations and exact optional property violations, so this comparison covers emitted declarations rather than the entire source graph.

### 0.23 candidate

The three archives from `2357cf8cbea4` passed checksum verification, isolated mise install, upgrade from published 0.22 and rollback. All nine stages passed strict declaration checks and Node/Bun consumers. Linux x64 ran natively; Kiri ran ARM64 under QEMU and Windows x64 under Wine. Native Windows and ARM64 installation and public asset selection remain unverified.

The packaged CLI built fresh and existing React and TanStack apps. In Chromium the new TanStack app hydrated and its Floe counter advanced from 0 to 1. The packaged Linux CLI also passed the 114 consumer comparisons below.

### 0.22 candidate

The three archives built from compiler revision `144a7dfddd34` passed checksum verification and isolated mise installation, upgrade from 0.21 and rollback. Linux x64 ran natively. Linux ARM64 ran under QEMU and Windows x64 under Wine, both in Kiri. All nine stages passed strict declaration checks and Node/Bun consumers. The upgrade previewed and applied syntax migration; rollback restored the previous sources. Native Windows and ARM64 results and public 0.22 downloads remain unverified.

The packaged CLI built fresh and existing React and TanStack apps. In Chromium, the new TanStack app hydrated and its Floe counter advanced from 0 to 1.

1. Run `bun run verify` with the checkout dependencies and browser prerequisites. It checks the paired examples in the language reference, failure paths, strict emitted TypeScript and editor integrations. Run the package, migration and adoption checks too. A supported program must not need a source edit just to satisfy the candidate.
2. On Linux x64 glibc, run `bun run dist:matrix` then `bun run verify:compatibility`. The second command needs recent mise with local `http:` archive support, curl, unzip, Node, Bun and the Kiri image built by the first command. Keep the [0.12 corpus](../tests/compatibility/0.12) unchanged across releases. Add a new case rather than replacing an old consumer to accommodate drift.
3. Each platform's mise installs its checksummed, unpublished archive in a clean home. Linux ARM64 runs under QEMU and Windows x64 under Wine in offline Kiri containers. Each installed compiler checks the project and builds ESM, source maps and declarations. The Linux host checks the same strict NodeNext consumer against each output and runs it with Node and Bun. This does not test GitHub asset selection, native Windows shell activation or ARM hardware. Wine can reject unversioned symlinks; the exact version must resolve through mise.
4. On each native target after publication, run `node scripts/verify-native.mjs PREVIOUS CURRENT` with exact published versions without `v`. This exercises GitHub asset selection through mise, separate builds in a Unicode path, execution and rollback. Record native host evidence independently of the archive tests.

### 0.23 consumer rehearsal

The isolated Wavelength consumer now uses Floe for job selection, position projection and image URL selection. Raw JSON parsing, the array check, title casing and construction of sparse date fields stay in TypeScript. Passing JavaScript’s Boolean as the presence predicate preserves the behavior of malformed payloads; a fallback callback avoids reading a stored token when the caller supplied one.

Against published 0.22 the original and migrated implementations agreed on 114 cases (84 job combinations, six malformed or absent job lists, 24 image inputs). The core typecheck and eight focused tests passed. The deployment workspace has not switched compilers.

The 0.23 rehearsal moves both image-field key unions and the exhaustive mapping into Floe using `OneOf`. The TypeScript method writes through the returned key and re-exports the existing public type names. The candidate passed the core typecheck, 87 focused tests, the package build and Bun and Node callers. Keep this conversion paired with its compiler: 0.22 rejects the literal return contract.

### 0.22 consumer rehearsal

Wavelength's customer module moved seven business helpers to Floe. The initial rehearsal compared published 0.21 with a disposable 0.22 conversion before the dedicated workspace moved to 0.22. Both passed the core typecheck and 79 focused tests. Across the original, migrated and converted implementations, all 72 parity comparisons passed. Restoring the original customer implementation passed six customer tests.

Keep the TypeScript class boundary, local calendar extraction and image mutation there for now. In 0.22 the exact image-field union came from TypeScript because the compiler widened literal return values. Generic payloads preserve nullable values without collapsing distinct absence states. Use explicit exported return types for isolated declarations.

## Native Windows handoff

On an authorized Windows x64 machine with Node and mise on `PATH`, copy only `scripts/verify-native.mjs` into a temporary directory. In PowerShell, run the following for the two published versions (advance both pins after publication):

```powershell
node --version
mise --version
node .\verify-native.mjs 0.27.0-privfloe.2 0.28.0-privfloe.1
if ($LASTEXITCODE -ne 0) { throw 'Floe qualification failed' }
```

Attach the Windows version, native architecture, tool versions and all three `PASS win32-x64` lines to the release review. A Windows process under Wine can report the same platform string. Record who verified the host was native. No global mise activation or private registry credentials are required.

## Production handoff

Record the consumer revision, previous and new toolchain pins, deployment identifier, checks on real requests and rollback evidence. Restore the previous application artifact with its matching pin and verify the same requests. Keep customer data and logs out of the compiler repository. Workspace-only checks do not qualify.

## 0.17 audit

The candidate from `c7fda2f9` passed the following checks against published 0.16. No grammar or package layout change is required. See the [release measurements](BASELINE.md).

| Surface | Evidence and decision |
|---|---|
| Language and evaluation | The conditional and argument-order suites passed for JS and TS. Diagnostics point to the result expression in incompatible branches. |
| CLI and configuration | The nested package and a separate standalone project passed same-size edits and restoration at all three stages. The standalone fixture required a build receipt. An invalid edit preserved every published file. |
| JavaScript, TypeScript and helpers | Both API directions passed. The strict client ran on Node and Bun with helpers separate from the root export. |
| Consumer | The workspace advanced from 0.15 to 0.16. User and constituent declarations were unchanged; 67 core and eight backend tests passed. The previous toolchain and consumer output worked in isolation. The 0.17 archive rebuilt disposable copies and passed API, runtime and strict consumer checks. |
| Distribution | All nine install, upgrade and rollback stages passed: Linux x64 locally, ARM64 under QEMU and Windows x64 under Wine. Linux x64 also passed GitHub/mise installation, upgrade and rollback using published 0.15 and 0.16. Repeat after publication. |

This is not RC1 approval. The emulated runs provide no native ARM64 or Windows host evidence, and the workspace rollback provides no production evidence.

## RC blockers

- An unexplained change in accepted source, emitted behavior or consumer types, or an outstanding reproducible wrong-code issue.
- Missing native installation and end-to-end evidence for the published artifacts on Linux x64, Linux ARM64 or Windows x64. Keep emulated evidence separate.
- No production validation of an upgraded consumer with its own tests and rollback path. Passing synthetic or copied workloads alone does not establish a production rollout.
- Any failed mandatory release gate. Missed performance stretch goals alone do not block a freeze.

### 0.37 external evidence

Native Linux x64 and ARM64 passed the staged rehearsal. Keep [#439](https://github.com/cowgoesmeow/privfloe/issues/439) open for native Windows x64. Published downloads are a post-approval check.

No production owner or deployment authorization is recorded on [#440](https://github.com/cowgoesmeow/privfloe/issues/440). Disposable copies of floe-test and wavelength-floe are the limit of current access. An application owner must approve a target and rollback window before any real traffic is used.

**Production rehearsal protocol (blocked, #440).** Before a run, the service owner must identify a single noncritical module, the traffic slice, the observation window, the accepted error and latency bounds, the on-call rollback operator and the explicit authorization. Save the previous compiler, source revision, manifest, lockfile, public declarations and deployable tree as one unit. Compare the candidate against the same requests, including a rejected input. Require matching public types, status codes, payloads and side effects. Stop on a contract difference, a breached bound, missing telemetry or withdrawn approval. Switch traffic back to the saved tree first; restore the pin and sources, rebuild, and confirm the same requests and telemetry before closing the incident. Record the owner's decision and times on #440. A local pass cannot authorize a rollout.

### 0.37 consumer evidence

The candidate passed all 18 integration tests in a disposable copy of floe-test. The separate Wavelength run copied the inputs from wavelength-floe and exercised the published compiler, the candidate and a rollback. Strict TypeScript consumers and Node/Bun execution passed. Neither run changes a consumer pin or represents production traffic.

The todo, store and Hono examples passed formatting, checking, generation and their application builds. For Vite, set both PATH and FLOE to the candidate directory and executable respectively; the examples otherwise look for a debug compiler. Package checks covered TypeScript 5.9, 6 and 7, negative consumer diagnostics and real package declarations. Existing React and TanStack projects keep their framework and bundler; Floe owns only the configured generated modules. For napi-rs, keep the generated loader, binary packaging, target selection and error handling with the native package. Import the typed JavaScript boundary as before; no native build support is implied.

The 0.37 site build used its local WASM compiler. It executed one example for each of the 19 library modules, checked all 223 registry entries, and verified 27 guide examples and six homepage examples. The candidate install instructions name an unpublished version until promotion.

The staged adoption gate ran all four projects: new and existing React and TanStack applications. The browser exercised the workflow, preserved state across a component edit, picked up a domain edit, reset after a hook change, showed the intentional error and recovered without a document reload. Configured browser applications execute their built domain module; existing applications also exercise Bun preload. The compiler-free runtime and mixed-language map checks passed. The mise walkthrough took six manual steps for the application and ten for the library; rollback restored the compiler, lockfile, API and artifacts after rejecting a breaking caller.

### 0.37 staged matrix

The reviewed candidate (source `97446ac7`, final pins `d89cd9fe`) produced identical SHA-256 manifests from the working directory and an independent source copy with its own native and Kiri build directories. The release allowlist, archive contents, VSIX, and archive and executable pins passed verification. These are staged artifacts, not publication evidence.

| Asset | SHA-256 |
|---|---|
| floe-linux-arm64.tar.gz | `667d61a8dc3217e31f0a2c920721e2d778a75ad5b7aa768a79c3d68457e0a985` |
| floe-linux-x64.tar.gz | `f9c261912788014c9e61bd654e6058ebb1f11d1635e30c4f5e077f0ba174b0da` |
| floe-vscode-0.37.0-privfloe.1.vsix | `21fa485991181c24db106fa93fc227067e6402ff8f05f559ea510fd6b42c62ea` |
| floe-windows-x64.zip | `4ecd54654fe7b0ef92178446dc4ea79884f4a57971c99f6083d0acf16d0705fb` |

Native Linux x64 and Linux ARM64 passed staged mise install, upgrade and rollback (0.36.0-privfloe.2 → 0.37.0-privfloe.1 → 0.36.0-privfloe.2). The ARM64 run used Linux 7.0.0-1015-oracle aarch64, glibc 2.43, mise 2026.12.16, Node 26.15.1 and Bun 1.5.0. At each step the checked program returned 42, a broken edit preserved the previous output byte for byte, and a repaired build returned 63 before restoring 42.

Separately, the compatibility suite checked all three platforms against frozen applications and declarations with Node and Bun consumers. Those Kiri runs used QEMU for ARM64 and Wine for Windows x64; Wine does not qualify as native Windows evidence.

The installed Neovim payload passed completion, commands, parser, opt-out, restart, upgrade, rollback and restoration. The packaged VSIX passed a fresh profile and 0.36.101 → 0.37.1 → 0.36.101, with diagnostics, formatting, completion and restart. The two editor releases use different version numbering from the compiler.
