import { writeFileSync } from "node:fs";
import { join, relative } from "node:path";

// `strict` alone doesn't override individual opt-outs inherited from an app.
export function strictOutput(app: string, out: string) {
  const config = join(out, "tsconfig.json");
  const src = relative(out, join(app, "src"));
  writeFileSync(config, JSON.stringify({
    extends: relative(out, join(app, "tsconfig.json")),
    compilerOptions: {
      rootDirs: [src, "src"], noEmit: true, noCheck: false, strict: true,
      alwaysStrict: true, noImplicitAny: true, noImplicitThis: true,
      strictBindCallApply: true, strictBuiltinIteratorReturn: true,
      strictFunctionTypes: true, strictNullChecks: true, strictPropertyInitialization: true,
      useUnknownInCatchVariables: true,
    },
    include: [src, "src"].flatMap(dir => [`${dir}/**/*.ts`, `${dir}/**/*.tsx`]),
    exclude: [],
  }));
  return config;
}

if (import.meta.main) strictOutput(process.argv[2], process.argv[3]);
