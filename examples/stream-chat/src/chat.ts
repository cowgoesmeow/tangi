import { completion } from "./sdk.js";
import { advance, type Transcript } from "./transcript.js";

const prompt = process.argv.slice(2).join(" ").trim();
if (!prompt) {
  console.error("Usage: chat <prompt>");
  process.exitCode = 2;
} else {
  const feed = completion(prompt);
  let state: Transcript = { text: "", complete: false };
  try {
    while (!state.complete) {
      const result = await advance(state, feed);
      if (!result.ok) {
        console.error(result.error.__tag);
        process.exitCode = 1;
        break;
      }
      state = result.value;
    }
    // Do not publish a partial answer on interruption, refusal or truncation.
    if (state.complete) console.log(state.text);
  } finally {
    await feed.return();
  }
}
