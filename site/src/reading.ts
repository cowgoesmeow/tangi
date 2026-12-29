const sections = document.querySelector<HTMLDetailsElement>("#sections")!;
const small = matchMedia("(max-width: 860px)");
sections.open = !small.matches;
small.onchange = () => {
  sections.open = !small.matches;
};
const modes = ["Tangi", "TypeScript", "Both"];
const pairs: { first: HTMLElement; second: HTMLElement; buttons: HTMLButtonElement[] }[] = [];
function choose(mode: string) {
  for (const { first, second, buttons } of pairs) {
    first.hidden = mode === "TypeScript";
    second.hidden = mode === "Tangi";
    buttons.forEach((b) => b.setAttribute("aria-pressed", String(b.textContent === mode)));
  }
}
function frame(pre: HTMLElement) {
  const block = document.createElement("div");
  block.className = "listing";
  const bar = document.createElement("div");
  bar.className = "listing-bar";
  const copy = document.createElement("button");
  copy.textContent = "Copy";
  copy.onclick = async () => {
    const code = pre.textContent ?? "";
    try {
      await navigator.clipboard.writeText(code);
      copy.textContent = "Copied";
    } catch {
      const range = document.createRange();
      range.selectNodeContents(pre);
      const selection = getSelection();
      selection?.removeAllRanges();
      selection?.addRange(range);
      copy.textContent = "Selected — press Ctrl/⌘ C";
    }
    setTimeout(() => (copy.textContent = "Copy"), 1600);
  };
  bar.append(
    pre.dataset.title ||
      ({ ts: "TypeScript", tangi: "Tangi", sh: "Shell", bash: "Shell" } as Record<string, string>)[
        pre.dataset.language ?? ""
      ] ||
      pre.dataset.language ||
      "Code",
    copy,
  );
  pre.replaceWith(block);
  block.append(bar, pre);
  return block;
}
for (const pre of document.querySelectorAll<HTMLElement>(".prose pre[data-language]")) {
  if (pre.closest(".listing")) continue;
  const next = pre.nextElementSibling;
  const first = frame(pre);
  if (
    pre.dataset.language !== "tangi" ||
    !(next instanceof HTMLElement) ||
    !next.matches('pre[data-language="ts"],pre[data-language="typescript"]')
  )
    continue;
  const second = frame(next);
  const switcher = document.createElement("div");
  switcher.className = "switcher";
  switcher.setAttribute("role", "group");
  switcher.setAttribute("aria-label", "Code shown in all comparisons");
  const buttons = modes.map((mode) => {
    const b = document.createElement("button");
    b.textContent = mode;
    b.onclick = () => {
      localStorage.setItem("tangi-compare", mode);
      choose(mode);
    };
    switcher.append(b);
    return b;
  });
  first.before(switcher);
  pairs.push({ first, second, buttons });
}
choose(localStorage.getItem("tangi-compare") || "Both");
const outline = document.querySelectorAll<HTMLAnchorElement>('.outline a[href^="#"]');
if (outline.length) {
  const observer = new IntersectionObserver(
    (entries) => {
      for (const entry of entries)
        if (entry.isIntersecting)
          for (const link of outline)
            link.classList.toggle("here", link.hash === "#" + entry.target.id);
    },
    { rootMargin: "-10% 0px -65%" },
  );
  document.querySelectorAll(".prose h2").forEach((heading) => observer.observe(heading));
}
export {};
