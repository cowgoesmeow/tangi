import OpenAI from "openai";

export type Feed<T> = AsyncIterator<T>;

// A normal completion ends with a finish reason, not just an exhausted socket.
export async function readNext<T>(feed: Feed<T>): Promise<
  { ok: true; value: T } | { ok: false; error: Error }
> {
  try {
    const item = await feed.next();
    if (item.done) return { ok: false, error: new Error("Missing finish reason") };
    return { ok: true, value: item.value };
  } catch (error) {
    return { ok: false, error: error instanceof Error ? error : new Error("Stream failed", { cause: error }) };
  }
}

export async function* completion(prompt: string) {
  const client = new OpenAI({ maxRetries: 0 });
  const stream = await client.chat.completions.create({
    model: process.env.OPENAI_MODEL ?? "gpt-4.1-mini",
    messages: [{ role: "user", content: prompt }],
    stream: true,
  });
  for await (const chunk of stream) {
    // The SDK types describe expected data; a compatible endpoint may violate it.
    const choice = chunk.choices[0];
    if (!choice) continue; // Usage-only chunk.
    const { content, refusal } = choice.delta;
    if (content != null && typeof content !== "string") throw new Error("Invalid content");
    yield {
      text: content ?? "",
      reason: refusal ? "refusal" : choice.finish_reason ?? "",
    };
  }
}
