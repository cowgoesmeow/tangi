import { defineConfig } from "astro/config";
import mdx from "@astrojs/mdx";
import react from "@astrojs/react";
import { unified } from "@astrojs/markdown-remark";
import { createHighlighter } from "shiki";
import { tangi, inlineTangi } from "../docs/highlight.mjs";
export default defineConfig({
  site: "https://tangi.cowgoesmoo.org",
  output: "static",
  integrations: [mdx(), react()],
  markdown: {
    processor: unified({ rehypePlugins: [inlineTangi(createHighlighter)] }),
    shikiConfig: {
      langs: [tangi],
      themes: { light: "github-light", dark: "github-dark" },
      defaultColor: false,
      transformers: [
        {
          pre(node) {
            node.properties["data-language"] = this.options.lang;
            const title = this.options.meta?.__raw?.match(/title="([^"]+)"/)?.[1];
            if (title) node.properties["data-title"] = title;
          },
        },
      ],
    },
  },
});
