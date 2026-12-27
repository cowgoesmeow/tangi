import { defineConfig } from "astro/config";
import starlight from "@astrojs/starlight";
import llms from "starlight-llms-txt";
import { unified } from "@astrojs/markdown-remark";
import { createHighlighter } from "shiki";
import { inlineFloe } from "../docs/highlight.mjs";
const projects = ["start", "why", "projects/**", "tutorials/**", "reference/**"];
export default defineConfig({
  site: "https://floe.cowgoesmoo.org",
  output: "static",
  markdown: { processor: unified({ rehypePlugins: [inlineFloe(createHighlighter)] }) },
  integrations: [
    starlight({
      title: "Floe",
      description:
        "An independent private fork of Floe, a functional language that compiles to TypeScript.",
      logo: { src: "./public/mark.svg" },
      favicon: "/mark.svg",
      components: {
        Hero: "./src/Home.astro",
        SocialIcons: "./src/Links.astro",
        PageTitle: "./src/Title.astro",
      },
      customCss: [
        "@fontsource-variable/manrope",
        "@fontsource-variable/jetbrains-mono",
        "./src/style.css",
      ],
      sidebar: [
        { label: "Start here", items: ["why", "start", "playground", "projects/editor"] },
        { label: "Language", items: ["language/tour", "language/data", "language/errors"] },
        {
          label: "Tutorials",
          items: [
            "tutorials",
            "tutorials/cookbook",
            "tutorials/migration",
            "tutorials/backend",
            "tutorials/readings",
            "tutorials/checkout",
          ],
        },
        { label: "Integration", items: ["projects/modules", "projects/interop"] },
        {
          label: "Reference",
          items: [
            "reference/cli",
            "reference/config",
            { label: "Downloads", link: "https://github.com/cowgoesmeow/floe-releases/releases" },
          ],
        },
      ],
      plugins: [
        llms({
          details:
            "These guides cover the independent privfloe fork, unaffiliated with the original Floe project.",
          promote: ["why", "start", "language/**", "tutorials/**"],
          exclude: ["index", "404", "playground"],
          customSelectors: { all: [".sl-anchor-link"] },
          customSets: [
            {
              label: "Language",
              paths: ["language/**"],
              description: "Functions, records, patterns and errors",
            },
            {
              label: "Projects",
              paths: projects,
              description: "Installation, tutorials, integrations and CLI reference",
            },
          ],
        }),
      ],
    }),
  ],
});
