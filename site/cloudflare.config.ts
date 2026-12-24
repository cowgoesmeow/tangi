import { defineConfig } from "cf/config";
export default defineConfig({
  worker: {
    name: "floe-docs",
    compatibilityDate: "2026-12-01",
    workersDev: false,
    domains: ["floe.cowgoesmoo.org"],
    assets: { notFoundHandling: "404-page" },
  },
});
