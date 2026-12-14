import { describe, expect, it } from "vitest";
import ptBR from "./locales/pt-BR";
import enUS from "./locales/en-US";
import enGB, { british } from "./locales/en-GB";
import { setLang, t } from "./i18n";
import pidSource from "../crates/obd-core/src/pid.rs?raw";

type Tree = { [k: string]: string | Tree };
function flat(node: Tree, prefix = "", out: Record<string, string> = {}): Record<string, string> {
  for (const [k, v] of Object.entries(node)) {
    const key = prefix ? `${prefix}.${k}` : k;
    if (typeof v === "string") out[key] = v;
    else flat(v, key, out);
  }
  return out;
}
const pt = flat(ptBR as unknown as Tree);
const us = flat(enUS as unknown as Tree);
const gb = flat(enGB as unknown as Tree);
const placeholders = (s: string) => (s.match(/\{\w+\}/g) ?? []).sort().join();

describe("translations", () => {
  it("gives every live parameter a name and description", () => {
    const catalog = pidSource.split("pub static PIDS:")[1].split("/// Every key")[0];
    const keys = [...catalog.matchAll(/\bpid[x]?\!\(\s*0x[0-9A-F]+,\s*"(\w+)"/g)].map((m) => m[1]);
    expect(keys.length).toBeGreaterThan(100);
    for (const messages of [ptBR, enUS, enGB]) {
      expect(Object.keys(messages.pids).sort()).toEqual([...keys, "battery_voltage", "calc_economy", "calc_fuel_flow"].sort());
      for (const [key, p] of Object.entries(messages.pids)) {
        expect(p.name.trim(), key).not.toBe("");
        expect(p.short.trim(), key).not.toBe("");
        expect(p.desc.trim(), key).not.toBe("");
      }
    }
  });

  it("every language has every text, with the same placeholders", () => {
    for (const other of [us, gb]) {
      expect(Object.keys(other).sort()).toEqual(Object.keys(pt).sort());
      for (const k of Object.keys(pt)) expect(`${k}: ${placeholders(other[k])}`).toBe(`${k}: ${placeholders(pt[k])}`);
    }
  });

  it("English (Europe) keeps the shape of American English: lists stay lists", () => {
    // A list turned into an object broke the Glossary and the search in en-GB.
    const shape = (n: unknown): unknown =>
      Array.isArray(n) ? n.map(shape) : n && typeof n === "object" ? Object.fromEntries(Object.entries(n).map(([k, v]) => [k, shape(v)])) : typeof n;
    expect(shape(enGB)).toEqual(shape(enUS));
    expect(Array.isArray(enGB.terms)).toBe(true);
    expect(enGB.terms.length).toBe(enUS.terms.length);
  });

  it("picks the singular word for one and the plural for any other number", () => {
    setLang("pt-BR");
    expect(t("sessions.recording", { frames: 1 })).toBe("Gravando: 1 leitura");
    expect(t("sessions.recording", { frames: 0 })).toBe("Gravando: 0 leituras");
    expect(t("sessions.recording", { frames: 1200 })).toBe("Gravando: 1.200 leituras");
    setLang("en-US");
    expect(t("sessions.recording", { frames: 1 })).toBe("Recording: 1 reading");
    setLang("pt-BR");
  });

  it("plural choices name a placeholder of the same text and have two words", () => {
    for (const [lang, texts] of [["pt-BR", pt], ["en-US", us], ["en-GB", gb]] as const)
      for (const [k, v] of Object.entries(texts))
        for (const m of v.matchAll(/\{(\w+)\|([^}]*)\}/g)) {
          expect(`${lang} ${k}: ${m[2].split("|").length}`).toBe(`${lang} ${k}: 2`);
          expect(v, `${lang} ${k}`).toContain(`{${m[1]}}`);
        }
  });

  it("Brazilian Portuguese avoids European Portuguese words", () => {
    // \b does not see "ã" or "ó" as letters: use Unicode letter boundaries.
    const pt_PT = /(?<!\p{L})(ecrã|ficheiro|utilizador|telemóvel|registo|travão|embraiagem|motor de arranque|gasóleo|contacto|definições|guardar como|actualizar|palavra-passe|aceder)(?!\p{L})/iu;
    expect("o ecrã está").toMatch(pt_PT);
    for (const [k, v] of Object.entries(pt)) expect(v, k).not.toMatch(pt_PT);
  });

  it("American English avoids British spelling", () => {
    const uk = /\b(litres?|kilometres?|colour|centre|refuell\w*|ageing|vapour|petrol|handbrake|motorway|tyres?)\b/i;
    for (const [k, v] of Object.entries(us)) expect(v, k).not.toMatch(uk);
  });

  it("English (Europe) avoids American spelling and words", () => {
    const usWords = /\b(liters?|kilometers?|gasoline|refueled|refueling|vapors?|center|color|windshield|check engine|highway|parking brake|recognize\w*)\b/i;
    for (const [k, v] of Object.entries(gb)) expect(v, k).not.toMatch(usWords);
    expect(british("Engine size (liters)")).toBe("Engine size (litres)");
    expect(british("The check engine light usually turns on too.")).toBe("The engine warning light usually turns on too.");
    expect(british("Normalized air mass; recognize it")).toBe("Normalised air mass; recognise it");
    expect(british("Tire Pressure Sensor Center")).toBe("Tyre Pressure Sensor Centre");
    expect(british("Check-engine light turned on; the check-engine light")).toBe("Engine warning light turned on; the engine warning light");
    expect(british("Distance traveled; authorize it")).toBe("Distance travelled; authorise it");
  });

  it("every static t() key used in the interface exists in the locale files", () => {
    const sources = import.meta.glob<string>(["./**/*.ts", "!./locales/**", "!./**/*.test.ts"], {
      query: "?raw",
      import: "default",
      eager: true,
    });
    const missing: string[] = [];
    for (const [file, text] of Object.entries(sources)) {
      for (const m of text.matchAll(/\bt\(\s*["']([a-zA-Z0-9_]+\.[a-zA-Z0-9_.-]+)["']/g)) {
        const key = m[1];
        if (!key.endsWith(".") && !(key in pt)) {
          missing.push(`${file}: ${key}`);
        }
      }
      for (const m of text.matchAll(/\bt\(\s*[^;)\n`]*\?\s*["']([a-zA-Z0-9_]+\.[a-zA-Z0-9_.-]+)["']\s*:\s*["']([a-zA-Z0-9_]+\.[a-zA-Z0-9_.-]+)["']/g)) {
        for (const key of [m[1], m[2]]) {
          if (!key.endsWith(".") && !(key in pt)) {
            missing.push(`${file}: ${key}`);
          }
        }
      }
    }
    expect(missing).toEqual([]);
  });

  it("provides distinct localized error messages for Demo, folder, missing and I/O codes across all 3 languages", () => {
    const codes = [
      "demo_artifact",
      "debug_folder",
      "debug_not_found",
      "history_not_found",
      "history_io",
      "history_keep_failed",
    ];
    for (const [lang, texts] of [["pt-BR", pt], ["en-US", us], ["en-GB", gb]] as const) {
      const seen = new Set<string>();
      for (const code of codes) {
        const msg = texts[`errors.${code}`];
        expect(msg?.trim(), `${lang} errors.${code}`).toBeTruthy();
        seen.add(msg);
      }
      expect(seen.size, `${lang} distinct error texts`).toBe(codes.length);
    }
  });
});
