import { describe, expect, it } from "vitest";
import { readFileSync } from "node:fs";

const css = readFileSync(new URL("../src/styles.css", import.meta.url), "utf8");

function hexToRgb(hex) {
  return [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16));
}

function mixSrgb(a, pctA, b) {
  const w = pctA / 100;
  return a.map((v, i) => v * w + b[i] * (1 - w));
}

function luminance(rgb) {
  const [r, g, b] = rgb.map((v) => v / 255).map((c) => (c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4));
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

function ratio(a, b) {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
}

function parseVars(block) {
  return Object.fromEntries([...block.matchAll(/--([\w-]+):\s*(#[0-9a-f]{6})/gi)].map((m) => [m[1], hexToRgb(m[2])]));
}

function allPalettes() {
  const out = [];
  const rootMatch = css.match(/:root\s*\{([^}]*)\}/);
  if (rootMatch) out.push(["dark", parseVars(rootMatch[1])]);
  for (const m of css.matchAll(/:root\[data-theme="([^"]+)"\]\s*\{([^}]*)\}/g)) {
    out.push([m[1], parseVars(m[2])]);
  }
  const sysLight = css.match(/@media\s*\(prefers-color-scheme:\s*light\)\s*\{[\s\S]*?:root:not\(\[data-theme\]\)\s*\{([^}]*)\}/);
  if (sysLight) out.push(["system-light", parseVars(sysLight[1])]);
  return out;
}

describe("sRGB contrast across all themes (WCAG AA >= 4.5:1)", () => {
  const palettes = allPalettes();

  it("covers all 8 theme palettes including system light", () => {
    expect(palettes.map(([name]) => name)).toEqual([
      "dark",
      "light",
      "night",
      "contrast",
      "amber",
      "terminal",
      "paper",
      "system-light",
    ]);
  });

  for (const [name, c] of palettes) {
    it(`${name}: text, muted, accent, ok, warn, primary button, danger button and active segment >= 4.5:1`, () => {
      for (const bgKey of ["surface", "bg", "surface-2"]) {
        const bg = c[bgKey];
        for (const fgKey of ["text", "muted", "accent", "ok", "warn"]) {
          expect(ratio(c[fgKey], bg), `${name} ${fgKey} on ${bgKey}`).toBeGreaterThanOrEqual(4.5);
        }
        // .btn-danger normal (55% danger + 45% text on 18% danger over bg) and hover (50% on 20% over bg)
        const dangerBg = mixSrgb(c.danger, 18, bg);
        const dangerFg = mixSrgb(c.danger, 55, c.text);
        expect(ratio(dangerFg, dangerBg), `${name} btn-danger on ${bgKey}`).toBeGreaterThanOrEqual(4.5);

        const dangerHoverBg = mixSrgb(c.danger, 20, bg);
        const dangerHoverFg = mixSrgb(c.danger, 50, c.text);
        expect(ratio(dangerHoverFg, dangerHoverBg), `${name} btn-danger:hover on ${bgKey}`).toBeGreaterThanOrEqual(4.5);
      }
      expect(ratio(c["accent-text"], c.accent), `${name} primary button`).toBeGreaterThanOrEqual(4.5);

      expect(ratio(c["accent-text"], c["accent-strong"]), name + " primary hover").toBeGreaterThanOrEqual(4.5);
      for (const bg of ["bg", "surface", "surface-2"]) {
        expect(ratio(c.accent, c[bg]), name + " focus ring").toBeGreaterThanOrEqual(3);
      }

      // .seg button[aria-pressed="true"] and .chip.on: 75% accent + 25% text on 18% accent + 82% surface
      const segBg = mixSrgb(c.accent, 18, c.surface);
      const segFg = mixSrgb(c.accent, 75, c.text);
      expect(ratio(segFg, segBg), `${name} active segment`).toBeGreaterThanOrEqual(4.5);
    });
  }
});
