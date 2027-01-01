import { expect, type Page } from "@playwright/test";

export async function nothingSticksOut(page: Page) {
  const outside = await page.evaluate(() => {
    const found: string[] = [];
    const texts = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
    while (texts.nextNode()) {
      const text = texts.currentNode as Text;
      const range = document.createRange();
      range.selectNodeContents(text);
      const block = text.parentElement!.closest("p, h1, h2, label, button, a, li");
      if (!block || text.parentElement!.closest(".sr-only")) continue;
      const { right } = block.getBoundingClientRect();
      if (range.getBoundingClientRect().right > right + 1 || right > innerWidth) found.push(text.data);
    }
    return found;
  });
  expect(outside).toEqual([]);
  const { width } = page.viewportSize()!;
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(width);
}
