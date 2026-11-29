import { describe, expect, it } from "vitest";
import { needsSafetyNotice, SAFETY_ITEMS, SAFETY_VERSION } from "./safety";
import ptBR from "./locales/pt-BR";
import enUS from "./locales/en-US";
import enGB from "./locales/en-GB";

describe("safety notice", () => {
  it("is shown until the current version is confirmed", () => {
    expect(needsSafetyNotice(null)).toBe(true);
    expect(needsSafetyNotice("")).toBe(true);
    expect(needsSafetyNotice("abc")).toBe(true);
    expect(needsSafetyNotice(String(SAFETY_VERSION - 1))).toBe(true);
    expect(needsSafetyNotice(String(SAFETY_VERSION))).toBe(false);
    expect(needsSafetyNotice(String(SAFETY_VERSION + 1))).toBe(false);
  });

  it("has every point translated", () => {
    for (const m of [ptBR, enUS, enGB]) {
      for (const id of SAFETY_ITEMS) {
        expect(m.safety.items[id].title.length).toBeGreaterThan(3);
        expect(m.safety.items[id].text.length).toBeGreaterThan(20);
      }
    }
  });

  // P3: when the notice's text changes, everyone sees it again only if
  // SAFETY_VERSION goes up. This fingerprint makes the change visible: if
  // it fails, decide whether the change is important (then raise
  // SAFETY_VERSION) and write down the new fingerprint below.
  it("text changes are noticed (raise SAFETY_VERSION if important)", () => {
    let h = 0x811c9dc5;
    for (const c of JSON.stringify(ptBR.safety.items)) h = Math.imul(h ^ c.codePointAt(0)!, 0x01000193) >>> 0;
    expect(`v${SAFETY_VERSION}:${h.toString(16)}`).toBe("v1:fc327298");
  });
});
