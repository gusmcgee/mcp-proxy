import { appendFile, readFile, rm } from "node:fs/promises";
import { text } from "node:stream/consumers";
import { setTimeout } from "node:timers/promises";

type Answer = "accept" | "decline" | "leave";

export async function showAndWaitForAnAnswer(message: string): Promise<Answer> {
  await appendFile("/tmp/prompts", JSON.stringify(message) + "\n");
  for (;;) {
    const written = await readFile("/tmp/answer", "utf8").catch(() => "");
    if (written) {
      await rm("/tmp/answer");
      return written as Answer;
    }
    await setTimeout(50);
  }
}

if (import.meta.main) {
  const action = await showAndWaitForAnAnswer(JSON.parse(await text(process.stdin)).message);
  const content = action === "accept" ? { sure: true } : {};
  console.log(JSON.stringify({ hookSpecificOutput: { hookEventName: "Elicitation", action, content } }));
}
