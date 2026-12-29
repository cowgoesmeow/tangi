import tangi from "./bun.ts";

await Bun.build({
  entrypoints: [process.argv[2] ?? "src/index.tg"],
  outdir: "dist/bun",
  target: "bun",
  sourcemap: "linked",
  plugins: [tangi()],
});
