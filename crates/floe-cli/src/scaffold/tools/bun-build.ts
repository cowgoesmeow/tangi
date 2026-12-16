import floe from "./bun.ts";

await Bun.build({
  entrypoints: [process.argv[2] ?? "src/index.fl"],
  outdir: "dist/bun",
  target: "bun",
  sourcemap: "linked",
  plugins: [floe()],
});
