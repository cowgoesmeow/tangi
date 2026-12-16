import { defineConfig } from "vite";
import tailwindcss from "@tailwindcss/vite";
import floe from "@floeorg/vite-plugin";
import path from "node:path";

export default defineConfig({
  plugins: [
    floe({
      compiler: process.env.FLOE ?? path.resolve(import.meta.dirname, "../../target/debug/floe"),
    }),
    tailwindcss(),
  ],
  resolve: {
    extensions: [".fl", ".ts", ".tsx", ".js", ".jsx"],
  },
});
