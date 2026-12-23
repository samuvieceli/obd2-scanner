// Global search (Ctrl+F / Ctrl+K): ranking of screens, parameters, glossary
// terms, trouble codes and functions (guided tests, ready-made panels, blocks
// of the Settings screen) for a typed query.
//
// Pure logic, no DOM. Accents and case are ignored ("rotacao" finds
// "Rotação"). Each word of the query must appear somewhere in the item;
// matches in the title count more than in the description, and a title that
// starts with the query comes first.

export type Kind = "screen" | "pid" | "term" | "monitor" | "dtc" | "doc" | "test" | "panel" | "setting";

/** Places where something is done; the others are readings and texts. */
const FUNCTIONS: Kind[] = ["screen", "test", "panel", "setting"];

/** Linking words of a query ("luz da injeção"), ignored next to real ones. */
const LINKING = new Set("a o as os e de do da dos das no na em the of to and in".split(" "));

export interface Entry {
  kind: Kind;
  /** Stable id (route id, PID key, term text, code). */
  id: string;
  title: string;
  /** Short words also searched as part of the title (e.g. "RPM", "STFT"). */
  alias?: string;
  /** Additional lookup terms: the request code, a former label, everyday words. */
  keywords?: string;
  /** Longer text, searched with less weight. */
  detail?: string;
}

export function normalize(s: string): string {
  return s
    .normalize("NFD")
    .replace(/[\u0300-\u036f]/g, "")
    .toLowerCase()
    .trim();
}

/** A full OBD2 trouble code such as P0301 or u0100. */
export function isDtcCode(q: string): boolean {
  return /^[PCBU][0-3][0-9A-F]{3}$/i.test(q.trim());
}

/** Score of an entry for the query; 0 means no match. */
export function score(query: string, e: Entry): number {
  const all = normalize(query).split(/\s+/).filter(Boolean);
  if (!all.length) return 0;
  const real = all.filter((w) => !LINKING.has(w));
  const words = real.length ? real : all;
  const head = normalize(`${e.title} ${e.alias ?? ""} ${e.id} ${e.keywords ?? ""}`);
  const body = normalize(e.detail ?? "");
  let s = 0;
  for (const w of words) {
    const at = head.indexOf(w);
    // A word start counts more than a match inside a word.
    if (at >= 0) s += at === 0 || /[\s(/·-]/.test(head[at - 1]) ? 10 : 6;
    else if (body.includes(w)) s += 2;
    else return 0;
  }
  const title = normalize(e.title);
  const q = normalize(query);
  if (title === q || normalize(e.alias ?? "") === q) s += 20;
  else if (title.startsWith(q)) s += 8;
  // What the program does comes before readings and texts that only share a
  // word with the query; a reading with exactly the typed name still wins.
  if (FUNCTIONS.includes(e.kind)) s += e.kind === "screen" ? 12 : 11;
  return s;
}

/** The best matches, highest score first, at most `limit`. */
export function search(query: string, entries: Entry[], limit = 12): Entry[] {
  return entries
    .map((e, i) => ({ e, i, s: score(query, e) }))
    .filter((x) => x.s > 0)
    .sort((a, b) => b.s - a.s || a.i - b.i)
    .slice(0, limit)
    .map((x) => x.e);
}
