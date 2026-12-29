import { defineConfig } from "vite";
import tailwindcss from "@tailwindcss/vite";
import tangi from "@tangilang/vite-plugin";
import path from "node:path";

export default defineConfig({
  plugins: [
    tangi({
      compiler: process.env.TANGI ?? path.resolve(import.meta.dirname, "../../target/debug/tangi"),
    }),
    tailwindcss(),
  ],
  resolve: {
    extensions: [".tg", ".ts", ".tsx", ".js", ".jsx"],
  },
});
