import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const css = readFileSync(new URL("./styles.css", import.meta.url), "utf8");

function luminance(hex: string): number {
  const [r, g, b] = [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16) / 255).map((c) => (c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4));
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}
const ratio = (a: string, b: string) => {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
};

/** Colors of the light theme, written twice (chosen by hand and following the system). */
function lightBlocks(): Record<string, string>[] {
  const blocks = [/:root\[data-theme="light"\]\s*\{([^}]*)\}/, /:root:not\(\[data-theme\]\)\s*\{([^}]*)\}/g];
  const texts = [css.match(blocks[0] as RegExp)![1], ...[...css.matchAll(blocks[1] as RegExp)].map((m) => m[1])];
  return texts.map((text) => Object.fromEntries([...text.matchAll(/--([\w-]+):\s*(#[0-9a-f]{6})/gi)].map((m) => [m[1], m[2]])));
}

describe("light theme contrast (text needs 4.5:1)", () => {
  it("has both copies of the light colors", () => {
    expect(lightBlocks().length).toBeGreaterThanOrEqual(2);
  });
  for (const [i, c] of lightBlocks().entries()) {
    it(`copy ${i + 1}: accent, ok and muted text on the backgrounds, white on the primary button`, () => {
      for (const bg of [c.surface, c.bg, c["surface-2"]]) {
        for (const fg of [c.accent, c.ok, c.muted, c.text]) expect(ratio(fg, bg)).toBeGreaterThanOrEqual(4.5);
      }
      expect(ratio(c["accent-text"], c.accent)).toBeGreaterThanOrEqual(4.5);
    });
  }
});
