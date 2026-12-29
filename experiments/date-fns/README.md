# Automatic migration: date-fns/constants

This experiment automatically converts the complete `date-fns/constants` public subpath from **date-fns 3.6.0**, not a rewritten API or a handwritten Tangi implementation. It does not claim migration of the entire date-fns package.

The unmodified TypeScript fixture is [`src/constants/index.ts` at tag v3.6.0](https://github.com/date-fns/date-fns/blob/v3.6.0/src/constants/index.ts), vendored as `upstream/constants.ts` with its MIT license. SHA-256: `53e302d460e721b24fb362a6599e00b28dd57c6cc6025b8efdaf9cec1c681dc1`. The original published runtime and declarations come from the exact npm dependency `date-fns@3.6.0`; TypeScript is pinned to 5.9.3 in this isolated experiment's lockfile.

```sh
cd experiments/date-fns
bun install --frozen-lockfile --ignore-scripts
TANGI=/absolute/path/to/current/tangi bun run verify
```

Verification runs real migration preview/publication, checks the original file is untouched, and builds the candidate as JavaScript plus declarations. It compares the generated API **in both directions against the published package declarations**, type-checks a TypeScript consumer assigning each module to the other's original API, and runs Node against the published package and generated replacement. Every export name and runtime value must match. A temporary `Math.pow` observation hook also checks module-initializer calls and their arguments; it is restored afterward. Chained constant initializers preserve dependencies and arithmetic evaluation order.

The verifier installs nothing and does not execute lifecycle scripts. It creates a temporary fixture, removes it on success, and retains it on failure. Set `TANGI_MIGRATION_KEEP=1` to retain a successful fixture too. Only the two pinned experiment dependencies are needed; no workspace dependency updates are involved.

## Residual limitations

- This is one public date-fns subpath, not a whole-package conversion. Date construction, mutation, default parameters, casts and other unsupported date-fns implementation forms still require reviewed migration.
- Optional structural data fields are represented with private structural helpers and `Partial`, without inserting defaults or materializing omitted keys. Readonly members, methods, explicit null/undefined optional payload types and incompatible resulting declarations are rejected rather than weakened.
- Current compiler support for utility types still limits reading optional fields and constructing fresh values of some optional aliases. Declaration/pass-through migration and access to required fields can succeed; candidates that cannot be checked are not written. Empty object literals have a specific rejection because `{}` is a Tangi block, not a faithful JavaScript empty object.
- Module initializer calls and function references can migrate when their local declaration dependencies can be ordered without changing constant evaluation order. Mutually recursive functions, forward/self constant dependencies and top-level await initializers retain specific rejections. Ambient runtime APIs remain rejected, except direct standard-library `Math` members supported by Tangi; local or ambient Math overrides are not silently admitted.
- Foreign or indirect initializer calls are rejected, including through transitive local helpers. Tangi's foreign-call boundary could otherwise catch a thrown dependency exception and let evaluation continue where the original TypeScript module aborted. This restriction also covers private initializers whose result is absent from public declarations; direct supported standard-library Math calls still migrate.
- API equality and these runtime consumers do not replace the original application's complete consumer tests. No compiler behavior or package implementation was changed to accommodate this experiment.
