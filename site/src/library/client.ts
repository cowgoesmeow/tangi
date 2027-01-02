import examples from "../../.compiler/examples.json";
import { digitsSchema } from "./examples";

let teardown: (() => void) | undefined;
function initializeLibrary() {
  teardown?.();
  const root = document.querySelector<HTMLElement>("[data-library]");
  if (!root) return;
  const search = root.querySelector<HTMLInputElement>("#library-search")!;
  const count = root.querySelector<HTMLElement>("[data-library-count]")!;
  const empty = root.querySelector<HTMLElement>("[data-library-empty]")!;
  const buttons = [...root.querySelectorAll<HTMLButtonElement>("[data-library-module]")];
  const sections = [...root.querySelectorAll<HTMLElement>("[data-module-section]")].map(
    (element) => ({
      element,
      module: element.dataset.moduleSection!,
      functions: [...element.querySelectorAll<HTMLElement>("[data-library-function]")],
    }),
  );
  const params = new URLSearchParams(location.search);
  let selected = params.get("module") ?? "";
  if (!sections.some((section) => section.module === selected)) selected = "";
  search.value = params.get("q") ?? "";
  const controller = new AbortController();
  const running = new Set<() => void>();
  teardown = () => {
    controller.abort();
    for (const stop of running) stop();
  };

  function filter(updateUrl = true) {
    const terms = search.value.toLowerCase().trim().split(/\s+/).filter(Boolean);
    let visible = 0;
    for (const section of sections) {
      let matches = 0;
      for (const entry of section.functions) {
        const show =
          (!selected || section.module === selected) &&
          terms.every((term) => entry.dataset.search!.includes(term));
        entry.hidden = !show;
        if (show) matches++;
      }
      section.element.hidden = matches === 0;
      visible += matches;
    }
    for (const button of buttons)
      button.setAttribute("aria-pressed", String(button.dataset.libraryModule === selected));
    count.textContent = `${visible} ${visible === 1 ? "function" : "functions"}${selected ? ` in ${selected}` : " across all modules"}${terms.length ? ` matching “${search.value.trim()}”` : ""}`;
    empty.hidden = visible !== 0;
    if (updateUrl) {
      const url = new URL(location.href);
      if (search.value.trim()) url.searchParams.set("q", search.value.trim());
      else url.searchParams.delete("q");
      if (selected) url.searchParams.set("module", selected);
      else url.searchParams.delete("module");
      history.replaceState(history.state, "", url);
    }
  }
  search.addEventListener("input", () => filter(), { signal: controller.signal });
  for (const button of buttons)
    button.addEventListener(
      "click",
      () => {
        selected = button.dataset.libraryModule!;
        filter();
      },
      { signal: controller.signal },
    );
  for (const button of root.querySelectorAll<HTMLButtonElement>("[data-library-reset]"))
    button.addEventListener(
      "click",
      () => {
        selected = "";
        search.value = "";
        filter();
        search.focus();
      },
      { signal: controller.signal },
    );

  for (const button of root.querySelectorAll<HTMLButtonElement>("[data-library-run]"))
    button.addEventListener(
      "click",
      () => {
        const example = examples.find((item) => item.module === button.dataset.libraryRun)!;
        const output = button
          .closest("[data-library-example]")!
          .querySelector<HTMLOutputElement>("[data-library-output]")!;
        const frame = document.createElement("iframe");
        frame.setAttribute("sandbox", "allow-scripts");
        frame.title = `${example.module} isolated example runner`;
        frame.hidden = true;
        button.disabled = true;
        output.textContent = "Running compiler-produced JavaScript in an isolated sandbox…";
        const token = crypto.getRandomValues(new Uint32Array(4)).join("-");
        const timeout = window.setTimeout(() => {
          output.textContent = "The example did not finish. You can try running it again.";
          stop();
        }, 5000);
        function stop() {
          clearTimeout(timeout);
          window.removeEventListener("message", receive);
          frame.remove();
          button.disabled = false;
          running.delete(stop);
        }
        function receive(event: MessageEvent<unknown>) {
          if (event.source !== frame.contentWindow || !event.data || typeof event.data !== "object")
            return;
          const data = event.data as Record<string, unknown>;
          if (data.token !== token || typeof data.result !== "string") return;
          const logs =
            Array.isArray(data.logs) && data.logs.every((item) => typeof item === "string")
              ? (data.logs as string[])
              : [];
          output.textContent = `${logs.length ? `Console: ${logs.join(" · ")}\n` : ""}${data.error === true ? "Error" : "Result"}: ${data.result}${data.error !== true && data.result !== example.expected ? " (unexpected result)" : ""}`;
          stop();
        }
        running.add(stop);
        window.addEventListener("message", receive);
        // Fixed compiler output only. No user source is evaluated on this origin (or on a server).
        // The sandbox has an opaque origin, no storage privileges and no network capability.
        const program = `const exports = {}; const logs = []; console.log = (...args) => logs.push(args.map(String).join(" "));
${example.javascript}
(async () => { try {
const fixture = ${example.fixture === "response" ? 'new Response("A local response")' : example.fixture === "record" ? "{ tea: 4, coffee: 6 }" : example.fixture === "schema" ? `(${digitsSchema.toString()})()` : "undefined"};
const result = await exports.sample(fixture);
parent.postMessage({ token: ${JSON.stringify(token)}, result: String(result), logs }, "*");
} catch (error) { parent.postMessage({ token: ${JSON.stringify(token)}, result: String(error), error: true, logs }, "*"); } })();`;
        frame.srcdoc = `<!doctype html><meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src 'unsafe-inline'; connect-src 'none'; form-action 'none'; base-uri 'none'"><script>${program.replace(/<\/script/gi, "<\\/script")}</script>`;
        root.append(frame);
      },
      { signal: controller.signal },
    );

  // A direct function link must stay visible even when arriving from a filtered URL.
  const target = document.getElementById(location.hash.slice(1));
  if (target?.matches("[data-library-function]")) {
    selected = target.closest<HTMLElement>("[data-module-section]")!.dataset.moduleSection!;
    search.value = "";
  }
  filter(false);
}
initializeLibrary();
document.addEventListener("astro:page-load", initializeLibrary);
