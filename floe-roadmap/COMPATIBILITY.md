# What a 1.0 freeze would cover

0.13 is a qualification release, not a stability promise. Treat a change to any behavior below as a compatibility review, even if the current examples still build.

| Surface | Keep compatible | Outside the promise |
|---|---|---|
| [Language](../docs/site/src/content/docs/docs/reference/semantics.md) | Accepted source, inference at public boundaries, matching, argument evaluation, failure propagation, module visibility and standard library behavior | Internal AST, optimization strategy, generated local names |
| [CLI](../docs/site/src/content/docs/docs/reference/cli.md) | Documented commands, flags, success/failure status, machine-readable fields and output ownership | Human diagnostic wording and timings |
| [Configuration](../docs/llms.txt) | `floe.config.fl` and `floe.jsonc` settings, runtime selection and project-relative paths | Cache contents, service wire protocol and editor scheduling |
| JavaScript | ESM paths and exports, relative imports, record keys, tagged layouts, `None` as `undefined`, side effects and evaluation order | Formatting, declaration order and source map bytes |
| TypeScript | Usable declaration entry points, assignability of inputs and outputs, generics, optionality and narrowing | Textually identical declarations or private helpers |

## Upgrade and rollback

Keep the previous binary pin, package lock, API snapshot and deployable output together. Before changing the pin, run `floe api snapshot --output public-api.json` for each public package. Check the same sources with the candidate, rebuild into a fresh output directory and run `floe api check public-api.json`. Typecheck actual callers and exercise runtime behavior separately: declarations cannot tell whether a key was omitted or whether a function ran twice. If a contract fails, restore the previous application and toolchain together. Do not mix generated trees or reuse caches from another compiler version.

## Release evidence

1. Run `bun run verify` with the checkout dependencies and browser prerequisites. It checks the paired examples in the language reference, failure paths, strict emitted TypeScript and editor integrations. Run the package, migration and adoption checks too. A supported program must not need a source edit just to satisfy the candidate.
2. On Linux x64 glibc, run `bun run dist:matrix` then `bun run verify:compatibility`. The second command needs recent mise with local `http:` archive support, curl, unzip, Node, Bun and the Kiri image built by the first command. Keep the [0.12 corpus](../tests/compatibility/0.12) unchanged across releases. Add a new case rather than replacing an old consumer to accommodate drift.
3. Each platform's mise installs its checksummed, unpublished archive in a clean home. Linux ARM64 runs under QEMU and Windows x64 under Wine in offline Kiri containers. Each installed compiler checks the project and builds ESM, source maps and declarations. The Linux host checks the same strict NodeNext consumer against each output and runs it with Node and Bun. This does not test GitHub asset selection, native Windows shell activation or ARM hardware. Wine can reject unversioned symlinks; the exact version must resolve through mise.
4. After publication, verify the release checksums and install via `mise install github:cowgoesmeow/floe-releases@VERSION` in clean environments. Use `mise exec github:cowgoesmeow/floe-releases@VERSION -- floe --version` with the actual version, without `v`.

## RC blockers

- An unexplained change in accepted source, emitted behavior or consumer types, or an outstanding reproducible wrong-code issue.
- Missing native installation and end-to-end evidence for the published artifacts on Linux x64, Linux ARM64 or Windows x64. Keep emulated evidence separate.
- No production validation of an upgraded consumer with its own tests and rollback path. Passing synthetic or copied workloads alone does not establish a production rollout.
- Any failed mandatory release gate. Missed performance stretch goals alone do not block a freeze.
