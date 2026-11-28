// Every finding, cause and clue the rules can produce must have a text in
// every language, and the causes must be shown as hypotheses.
import { describe, expect, it } from "vitest";
import rules from "../crates/obd-core/src/interpret.rs?raw";
import hints from "./mode06hints.ts?raw";
import patterns from "./dtcpatterns.ts?raw";
import ptBR from "./locales/pt-BR";
import enUS from "./locales/en-US";
import enGB from "./locales/en-GB";
import { setLang } from "./i18n";
import { findingCauses, findingLine, findingText } from "./views/findings";
import type { Finding } from "./api";

// Rule code only (the Rust tests use made-up ids too).
const code = rules.slice(0, rules.indexOf("#[cfg(test)]")) + hints + patterns;
const all = (re: RegExp, text = code) => [...text.matchAll(re)].map((m) => m[1]);
const quoted = (lists: string[]) => lists.flatMap((l) => all(/"(\w+)"/g, l));

const findingIds = new Set([
  ...all(/finding\(\s*"(\w+)"/g),
  ...all(/id: "(\w+)"/g),
  ...all(/id: `(\w+)_b\$\{bank\}`/g),
  ...all(/id\("(\w+)"\)/g).map((w) => `mixture_${w}`),
  "mixture_ok",
  ...all(/pattern\("(\w+)"/g, patterns).map((w) => `dtc_${w}`),
]);
const causeIds = new Set([
  ...quoted(all(/because\(&\[([^\]]*)\]/g)),
  ...quoted(all(/causes: \[([^\]]*)\]/g)),
  ...quoted(all(/causes = \[([^\]]*)\]/g)),
  ...quoted([...hints.matchAll(/\? \[("[^\]]*)\] : \[("[^\]]*)\]/g)].flatMap((m) => [m[1], m[2]])),
  ...quoted(all(/clue\(\s*"\w+",\s*&\[([^\]]*)\]/g)),
  ...all(/=> "(\w+)",/g),
  // Cause lists in the code patterns (codes are upper case).
  ...quoted(all(/(?<!clues: )\[("[a-z_0-9]+"[^\]]*)\]/g, patterns)),
]);
const clueIds = new Set([...all(/clue\(\s*"(\w+)"/g), ...all(/clues: \["(\w+)"\]/g), ...all(/clue\(\{.*?\}, "(\w+)"/g, patterns)]);

describe("finding texts", () => {
  it("found the ids in the rules", () => {
    expect(findingIds.size).toBeGreaterThanOrEqual(40);
    expect(causeIds.size).toBeGreaterThan(50);
    expect(clueIds.size).toBeGreaterThan(15);
  });

  for (const [lang, m] of Object.entries({ "pt-BR": ptBR, "en-US": enUS, "en-GB": enGB })) {
    it(`every finding, cause and clue has a text in ${lang}`, () => {
      const findings = m.findings as Record<string, string>;
      const causes = m.causes as Record<string, { name: string; check: string }>;
      const clues = m.clues as Record<string, string>;
      for (const id of findingIds) expect(findings[id], `findings.${id}`).toBeTruthy();
      for (const id of causeIds) expect(causes[id]?.name && causes[id]?.check, `causes.${id}`).toBeTruthy();
      for (const id of clueIds) expect(clues[id], `clues.${id}`).toBeTruthy();
      // No unused texts left behind.
      for (const id of Object.keys(causes)) expect(causeIds.has(id), `unused causes.${id}`).toBe(true);
      for (const id of Object.keys(clues)) expect(clueIds.has(id), `unused clues.${id}`).toBe(true);
    });
  }
});

describe("causes on screen", () => {
  const lean: Finding = {
    id: "mixture_lean_b2",
    severity: "info",
    values: { stft: 4, ltft: 8, total: 12, idle: 14, cruise: 2 },
    causes: ["bank_side", "vacuum_leak", "fuel_pressure_low"],
    clues: ["one_bank", "lean_idle_only"],
  };

  it("says the cause cannot be pinned down and lists hypotheses in order", () => {
    setLang("pt-BR");
    const c = findingCauses(lean)!;
    expect(c.intro).toMatch(/Não dá para cravar/);
    expect(c.causes.map((x) => x.name)).toEqual([
      "Algo só desse lado do motor (banco 2)",
      "Entrada falsa de ar",
      "Pouca pressão de combustível",
    ]);
    expect(c.clues[0]).toBe("Só o banco 2 está assim: a causa deve estar desse lado do motor.");
    expect(c.clues[1]).toContain("(14%)");
    expect(findingLine(lean)).toContain("1) Algo só desse lado do motor (banco 2); 2) Entrada falsa de ar");
  });

  it("one cause is the likely one, not a certainty; none shows only the finding", () => {
    setLang("en-US");
    expect(findingCauses({ ...lean, causes: ["vacuum_leak"], clues: [] })!.intro).toBe("Most likely cause:");
    const ok: Finding = { id: "coolant_ok", severity: "ok", values: { value: 90 } };
    expect(findingCauses(ok)).toBeNull();
    expect(findingLine(ok)).toBe(findingText(ok));
    setLang("pt-BR");
  });
});
