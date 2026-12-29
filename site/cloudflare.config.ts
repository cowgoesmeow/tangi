import { defineConfig } from "cf/config";
export default defineConfig({
  worker: {
    name: "tangi-docs",
    compatibilityDate: "2026-12-01",
    workersDev: false,
    domains: ["tangi.cowgoesmoo.org"],
    assets: { notFoundHandling: "404-page" },
  },
});
