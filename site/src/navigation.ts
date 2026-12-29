const root = document.documentElement;
const mode = document.querySelector<HTMLSelectElement>("#mode")!;
mode.value = localStorage.getItem("tangi-theme") || "auto";
mode.onchange = () => {
  if (mode.value === "auto") localStorage.removeItem("tangi-theme");
  else localStorage.setItem("tangi-theme", mode.value);
  root.dataset.theme =
    localStorage.getItem("tangi-theme") ||
    (matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light");
};
const menu = document.querySelector<HTMLButtonElement>("#menu")!;
function toggle(open: boolean) {
  menu.setAttribute("aria-expanded", String(open));
  document.querySelector("#primary")!.classList.toggle("open", open);
}
menu.onclick = () => toggle(menu.getAttribute("aria-expanded") !== "true");
const dialog = document.querySelector<HTMLDialogElement>("#finder")!;
const input = dialog.querySelector("input")!;
const status = dialog.querySelector("p")!;
const matches = document.querySelector("#matches")!;
function openSearch() {
  toggle(false);
  dialog.showModal();
  input.select();
}
document.querySelector<HTMLButtonElement>("#search-open")!.onclick = openSearch;
document.querySelector<HTMLButtonElement>("#dismiss")!.onclick = () => dialog.close();
dialog.onclick = (e) => {
  if (e.target === dialog || (e.target as Element).closest("a")) dialog.close();
};
document.addEventListener("keydown", (e) => {
  if (e.key === "Escape") toggle(false);
  const typing = (e.target as Element).closest("input,select,textarea,[contenteditable]");
  if (!typing && (e.key === "/" || (e.key === "k" && (e.ctrlKey || e.metaKey)))) {
    e.preventDefault();
    openSearch();
  }
});
input.onkeydown = (e) => {
  const first = matches.querySelector("a");
  if (e.key === "Enter") first?.click();
  if (e.key === "ArrowDown") first?.focus();
};
type Hit = { data: () => Promise<{ url: string; meta: { title: string }; excerpt: string }> };
let revision = 0;
input.oninput = async () => {
  const id = ++revision;
  const query = input.value.trim();
  matches.replaceChildren();
  status.textContent = query ? "Searching…" : "Type to search this site.";
  if (!query) return;
  try {
    const path = "/pagefind/pagefind.js";
    const engine = await import(/* @vite-ignore */ path);
    const results: Hit[] = (await engine.search(query)).results;
    const hits = await Promise.all(results.slice(0, 12).map((hit) => hit.data()));
    if (id !== revision) return;
    status.textContent = hits.length
      ? `Showing ${hits.length} of ${results.length}`
      : "No matches. Try a shorter term.";
    for (const hit of hits) {
      const link = document.createElement("a");
      link.href = hit.url;
      const title = document.createElement("strong");
      title.textContent = hit.meta.title;
      const excerpt = new DOMParser().parseFromString(hit.excerpt, "text/html");
      link.append(title, excerpt.body.textContent ?? "");
      matches.append(link);
    }
  } catch {
    if (id === revision)
      status.textContent = "Search index unavailable. Try the built site or browse Docs.";
  }
};
export {};
