import { build } from "esbuild";
import floe from "./esbuild.ts";

await build({
  entryPoints: [process.argv[2] ?? "src/index.fl"],
  outdir: "dist/esbuild",
  bundle: true,
  format: "esm",
  sourcemap: true,
  jsx: "automatic",
  plugins: [floe()],
});
