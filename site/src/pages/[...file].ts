import { getCollection } from "astro:content";
import type { APIRoute } from "astro";
export async function getStaticPaths() {
  const entries = (await getCollection("docs")).sort((a, b) => a.id.localeCompare(b.id));
  const maps = [
    "llms.txt",
    "llms-full.txt",
    "llms-small.txt",
    "_llms-txt/language.txt",
    "_llms-txt/projects.txt",
  ];
  return maps.map((file) => {
    const section = file.startsWith("_llms-txt/") ? file.split("/")[1].split(".")[0] : "";
    const body = entries
      .filter((d) => !section || d.id.startsWith(section + "/"))
      .map((d) =>
        file === "llms.txt" || file === "llms-small.txt"
          ? "- [" + d.data.title + "](" + new URL("/" + d.id + "/", import.meta.env.SITE) + ")"
          : "## " + d.data.title + "\n\n" + d.body,
      )
      .join("\n\n");
    return { params: { file }, props: { body: "# Floe\n\n" + body + "\n" } };
  });
}
export const GET: APIRoute = ({ props }) =>
  new Response(props.body, { headers: { "Content-Type": "text/plain; charset=utf-8" } });
