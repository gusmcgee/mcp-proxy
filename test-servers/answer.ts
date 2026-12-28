// The person at the screen: writes down each prompt that an app shows, and waits until the test has written an answer.
// Claude Code runs this as its `Elicitation` hook. codex.ts uses the function.
import { appendFile, readFile, rm } from "node:fs/promises";
import { text } from "node:stream/consumers";
import { setTimeout } from "node:timers/promises";

/** Returns "accept", "decline" or, for Codex, "leave". */
export async function answer(message: string): Promise<string> {
  await appendFile("/tmp/prompts", JSON.stringify(message) + "\n");
  for (;;) {
    const written = await readFile("/tmp/answer", "utf8").catch(() => "");
    if (written) {
      await rm("/tmp/answer");
      return written;
    }
    await setTimeout(50);
  }
}

if (import.meta.main) {
  const action = await answer(JSON.parse(await text(process.stdin)).message);
  const content = action === "accept" ? { sure: true } : {};
  console.log(JSON.stringify({ hookSpecificOutput: { hookEventName: "Elicitation", action, content } }));
}
