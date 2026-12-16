import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { once } from "node:events";
import { createServer } from "node:http";
import { test } from "node:test";

function event(content: unknown, finish_reason: string | null = null) {
  const choices = [{ index: 0, delta: { content }, finish_reason }];
  return "data: " + JSON.stringify({ choices }) + "\n\n";
}

for (const runtime of ["node", "bun"]) {
  test(runtime + ": real SDK requests and streaming transcript outcomes", async (t) => {
    const received: string[] = [];
    const server = createServer(async (req, res) => {
      assert.equal(req.method, "POST");
      assert.equal(req.url, "/v1/chat/completions");
      let body = "";
      for await (const part of req) body += part;
      const { messages, model, stream } = JSON.parse(body);
      assert.equal(stream, true);
      assert.equal(model, "local-test");
      const prompt = messages[0].content;
      received.push(prompt);
      if (prompt === "unavailable") {
        res.writeHead(503, { "content-type": "application/json" });
        res.end(JSON.stringify({ error: { message: "private upstream detail" } }));
        return;
      }
      res.writeHead(200, { "content-type": "text/event-stream" });
      res.write('data: {"choices":[]}\n\n');
      if (prompt === "empty") return res.end(event("  ", "stop"));
      const first = Buffer.from(event("café"));
      const split = first.indexOf("é") + 1;
      res.write(first.subarray(0, split));
      res.write(first.subarray(split));
      if (prompt === "refusal") {
        return res.end('data: {"choices":[{"delta":{"refusal":"declined"},"finish_reason":"stop"}]}\n\n');
      }
      if (prompt === "success") {
        // Deliberately leave the socket open: the consumer must not buffer until EOF.
        res.write(event(" au") + event(" lait", "stop"));
        return;
      }
      if (prompt === "eof") return res.end("data: [DONE]\n\n");
      if (prompt === "malformed") return res.end(event(42, "stop"));
      res.end(event(null, prompt));
    });
    server.listen(0, "127.0.0.1");
    await once(server, "listening");
    t.after(() => {
      server.close();
      server.closeAllConnections();
    });
    const address = server.address();
    assert(address && typeof address !== "string");
    const env = {
      PATH: process.env.PATH,
      OPENAI_BASE_URL: "http://127.0.0.1:" + address.port + "/v1",
      OPENAI_API_KEY: "local-test",
      OPENAI_MODEL: "local-test",
    };
    const cases = [
      ["success", ""], ["empty", "EmptyReply"], ["length", "Truncated"],
      ["content_filter", "Refused"], ["tool_calls", "UnsupportedFinish"],
      ["refusal", "Refused"],
      ["eof", "Interrupted"], ["malformed", "Interrupted"], ["unavailable", "Interrupted"],
    ];
    for (const [prompt, error] of cases) {
      await new Promise<void>((resolve, reject) => {
        execFile(runtime, ["dist/src/chat.js", prompt], { env, timeout: 5000 }, (err, stdout, stderr) => {
          try {
            assert.equal(err?.code ?? 0, error ? 1 : 0, prompt + ": " + (err?.message ?? stderr));
            assert.equal(stderr, error ? error + "\n" : "", prompt);
            assert.equal(stdout, error ? "" : "café au lait\n", prompt);
            resolve();
          } catch (failure) {
            reject(failure);
          }
        });
      });
    }
    assert.deepEqual(received, cases.map(([prompt]) => prompt));
  });
}
