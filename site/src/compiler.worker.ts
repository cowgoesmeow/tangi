import init, { compile } from "../.compiler/tangi_wasm.js";

export interface Preview {
  output: string;
  success: boolean;
  diagnostics: { line: number; column: number; code?: string; severity: string; message: string }[];
}

const ready = init();
self.onmessage = async ({ data }: MessageEvent<{ id: number; source: string }>) => {
  try {
    await ready;
    const result: Preview = compile(data.source);
    // The CLI's inline source map contains the entire input on one long line.
    result.output = result.output.replace(/^\/\/# sourceMappingURL=data:.*$/m, "").trimEnd();
    self.postMessage({ id: data.id, result });
  } catch {
    self.postMessage({ id: data.id, error: true });
  }
};
self.onunhandledrejection = (event) => {
  event.preventDefault();
  self.postMessage({ error: true });
};
