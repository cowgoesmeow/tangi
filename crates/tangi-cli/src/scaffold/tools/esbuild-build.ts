import { build } from "esbuild";
import tangi from "./esbuild.ts";

await build({
  entryPoints: [process.argv[2] ?? "src/index.tg"],
  outdir: "dist/esbuild",
  bundle: true,
  format: "esm",
  sourcemap: true,
  jsx: "automatic",
  plugins: [tangi()],
});
