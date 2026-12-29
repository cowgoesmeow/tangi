import { getCollection } from "astro:content";
import type { APIRoute } from "astro";
import reference from "../agent-reference.md?raw";
export async function getStaticPaths() {
  const entries = (await getCollection("docs")).sort((a, b) => a.id.localeCompare(b.id));
  const maps = [
    "reference.md",
    "llms.txt",
    "llms-full.txt",
    "llms-small.txt",
    "_llms-txt/language.txt",
    "_llms-txt/projects.txt",
  ];
  return maps.map((file) => {
    if (file === "reference.md") return { params: { file }, props: { body: reference } };
    const section = file.startsWith("_llms-txt/") ? file.split("/")[1].split(".")[0] : "";
    const body = entries
      .filter((d) => !section || d.id.startsWith(section + "/"))
      .map((d) =>
        file === "llms.txt" || file === "llms-small.txt"
          ? "- [" + d.data.title + "](" + new URL("/" + d.id + "/", import.meta.env.SITE) + ")"
          : "## " + d.data.title + "\n\n" + d.body,
      )
      .join("\n\n");
    const intro =
      file === "llms-full.txt"
        ? reference.trimEnd()
        : "# Tangi\n\nTangi 0.39.0 is in development, not published. Source access is private; follow /start/ for authorized source setup. Floe archive binaries use different names.\n\n[Compiler and interop contracts](" +
          new URL("/reference.md", import.meta.env.SITE) +
          ")";
    return { params: { file }, props: { body: intro + "\n\n" + body + "\n" } };
  });
}
export const GET: APIRoute = ({ props, params }) => {
  const type = params.file === "reference.md" ? "text/markdown" : "text/plain";
  return new Response(props.body, { headers: { "Content-Type": type + "; charset=utf-8" } });
};
