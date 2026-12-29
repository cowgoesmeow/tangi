import { findProjectRoot } from "@tangilang/core";
import { registerHooks } from "node:module";
import { statSync } from "node:fs";
import { dirname, join, relative, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

/**
 * Find the compiled .ts/.tsx output in .tangi/ for a given .tg file.
 * Returns the absolute path if found, null otherwise.
 */
function findCompiledPath(
  flFile: string,
  projectRoot: string,
): string | null {
  const rel = relative(projectRoot, flFile);
  const tangiDir = join(projectRoot, ".tangi");

  for (const ext of ["tsx", "ts"]) {
    const outPath = join(tangiDir, rel).replace(/\.tg$/, `.${ext}`);
    try {
      statSync(outPath);
      return outPath;
    } catch {}
  }
  return null;
}

/**
 * If `path` lives under `projectRoot/.tangi/`, return the corresponding
 * path under `projectRoot/` (the "source mirror"). Returns null when
 * `path` is outside `.tangi/`.
 *
 * Used to recover when a compiled `.tg.ts` in `.tangi/` imports a
 * hand-written `.ts` sibling: that sibling lives in `src/`, never
 * gets copied into `.tangi/`, and Node's default resolver can't find
 * it. Reflecting the parent path back into `src/` lets Node resolve
 * the sibling from its real location.
 */
function srcMirrorOf(path: string, projectRoot: string): string | null {
  const tangiDir = join(projectRoot, ".tangi");
  const rel = relative(tangiDir, path);
  if (rel.startsWith("..") || rel.startsWith("/")) return null;
  return join(projectRoot, rel);
}

/**
 * Probe the filesystem for `target`, trying TS/JS extensions and
 * `index.*` variants. Node ESM strict mode requires explicit
 * extensions on relative imports, but Tangi's codegen passes through
 * extensionless source paths unchanged — so once we've reflected the
 * parent back into `src/` we have to do the extension lookup the
 * default resolver would have done in a non-strict world.
 */
function probeExtensions(target: string): string | null {
  const candidates = [
    target,
    `${target}.ts`,
    `${target}.tsx`,
    `${target}.mts`,
    `${target}.cts`,
    `${target}.js`,
    `${target}.mjs`,
    `${target}.cjs`,
    join(target, "index.ts"),
    join(target, "index.tsx"),
    join(target, "index.mts"),
    join(target, "index.cts"),
    join(target, "index.js"),
    join(target, "index.mjs"),
    join(target, "index.cjs"),
  ];
  for (const candidate of candidates) {
    try {
      if (statSync(candidate).isFile()) return candidate;
    } catch {}
  }
  return null;
}

registerHooks({
  resolve(specifier, context, nextResolve) {
    // Tangi-source import (`./foo.tg`): rewrite to the compiled `.tangi/`
    // path. Bare `.tg` specifiers fall through to default resolution.
    if (specifier.endsWith(".tg") && specifier.startsWith(".")) {
      const parentPath = context.parentURL
        ? fileURLToPath(context.parentURL)
        : join(process.cwd(), "__entry__");
      const flFile = resolve(dirname(parentPath), specifier);
      const projectRoot = findProjectRoot(dirname(flFile));
      const compiled = findCompiledPath(flFile, projectRoot);

      if (compiled) {
        return {
          url: pathToFileURL(compiled).href,
          shortCircuit: true,
        };
      }

      throw new Error(
        `Tangi: compiled output not found for "${specifier}". ` +
          `Run \`tangi build\` or \`tangi watch\` first.`,
      );
    }

    // Anything else: try default resolution. If it fails AND the parent
    // is a compiled file under `.tangi/`, retry by probing the same
    // relative path from the corresponding `src/` location — that's
    // where hand-written sibling `.ts` files live (they never get
    // copied into `.tangi/`).
    try {
      return nextResolve(specifier, context);
    } catch (err) {
      if (
        !specifier.startsWith(".") ||
        !context.parentURL ||
        (err as { code?: string })?.code !== "ERR_MODULE_NOT_FOUND"
      ) {
        throw err;
      }
      const parentPath = fileURLToPath(context.parentURL);
      const projectRoot = findProjectRoot(dirname(parentPath));
      const srcParent = srcMirrorOf(parentPath, projectRoot);
      if (!srcParent) throw err;
      const target = resolve(dirname(srcParent), specifier);
      const probed = probeExtensions(target);
      if (!probed) throw err;
      return {
        url: pathToFileURL(probed).href,
        shortCircuit: true,
      };
    }
  },
});
