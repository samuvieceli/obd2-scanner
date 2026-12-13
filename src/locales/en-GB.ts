// English (Europe): British spelling and words, for metric countries.
// Built from en-US.ts so a new text needs writing only once: `british()`
// turns American spelling and words into British ones, and `OVERRIDES`
// replaces the few texts that need different wording. Default units for this
// language (km/h, °C, L/100 km, bar) are in ../unit-presets.ts.
import type { Messages } from "./pt-BR";
import enUS from "./en-US";

/** American → British, applied as whole words; capitalised forms follow. */
const WORDS: [RegExp, string][] = [
  [/"check engine" light/g, "engine warning light"],
  [/\bcheck engine light\b/g, "engine warning light"],
  [/\bCheck engine light\b/g, "Engine warning light"],
  [/\bcheck-engine light\b/g, "engine warning light"],
  [/\bCheck-engine light\b/g, "Engine warning light"],
  [/\b([Tt])ravel(ed|ing|er|ers)\b/g, "$1ravell$2"],
  [/\bgasoline\b/g, "petrol"],
  [/\bGasoline\b/g, "Petrol"],
  [/\b([Ll])iter(s?)\b/g, "$1itre$2"],
  [/\b([Kk])ilometer(s?)\b/g, "$1ilometre$2"],
  [/\b([Rr])efuel(ed|ing)\b/g, "$1efuell$2"],
  [/\baging\b/g, "ageing"],
  [/\b([Vv])apor(s?)\b/g, "$1apour$2"],
  [/\b([Cc])enter\b/g, "$1entre"],
  [/\b([Cc])olor(s?)\b/g, "$1olour$2"],
  [/\bwindshield\b/g, "windscreen"],
  [/\bgas station(s?)\b/g, "petrol station$1"],
  [/\b([Mm])aneuver(s?)\b/g, "$1anoeuvre$2"],
  [/\bgray(ed)?\b/g, "grey$1"],
  [/\b([Tt])ire(s?)\b/g, "$1yre$2"],
  [/\bcatalog\b/g, "catalogue"],
  [/\b([Ll])icense(s?)\b/g, "$1icence$2"],
  [/\bparking brake set\b/g, "handbrake on"],
  [/\bhighway\b/g, "motorway"],
  [/\bpassing\b/g, "overtaking"],
  [/\b([Rr]ecogni|[Ss]tandardi|[Nn]ormali|[Hh]armoni|[Ss]peciali|[Oo]rgani|[Mm]inimi|[Mm]aximi|[Ss]ummari|[Cc]ustomi|[Pp]rioriti|[Oo]ptimi|[Aa]uthori)z(e|ed|es|ing|ation)\b/g, "$1s$2"],
  [/\b([Aa])nalyz(e|ed|es|ing)\b/g, "$1nalys$2"],
];

export function british(text: string): string {
  return WORDS.reduce((s, [re, to]) => s.replace(re, to), text);
}

type Tree = { [k: string]: Node };
type Node = string | number | boolean | null | Node[] | Tree;

/** Applies `f` to every text, keeping lists as lists (the Glossary terms are one). */
function mapTree<T extends Node>(node: T, f: (s: string) => string): T {
  if (typeof node === "string") return f(node) as T;
  if (Array.isArray(node)) return node.map((x) => mapTree(x, f)) as T;
  if (node && typeof node === "object") return Object.fromEntries(Object.entries(node).map(([k, v]) => [k, mapTree(v, f)])) as T;
  return node;
}

const isTree = (n: Node | undefined): n is Tree => !!n && typeof n === "object" && !Array.isArray(n);

/** Deep merge: `extra` replaces single texts (or whole lists) of `base`. */
function merge(base: Tree, extra: Tree): Tree {
  const out: Tree = { ...base };
  for (const [k, v] of Object.entries(extra)) out[k] = isTree(v) ? merge(isTree(base[k]) ? base[k] : {}, v) : v;
  return out;
}

/** Texts whose wording (not only spelling) differs from American English. */
const OVERRIDES: Tree = {
  pids: {
    def_concentration: { name: "AdBlue concentration", short: "AdBlue concentration", aliases: "DEF urea SCR" },
    def_temperature: { name: "AdBlue temperature", short: "AdBlue temp", aliases: "DEF SCR" },
    def_level: { name: "AdBlue tank level", short: "AdBlue level", aliases: "DEF SCR" },
  },
  cost: {
    pricePlaceholder: "e.g. 1.79",
  },
  refuel: {
    badLitres: "Enter the amount the pump showed, for example 38.5.",
  },
};

let cached: Messages | null = null;

/** Builds and caches the British English dictionary on first demand. */
export function getEnGB(): Messages {
  return (cached ??= merge(mapTree(enUS as unknown as Tree, british), OVERRIDES) as unknown as Messages);
}

const enGB = new Proxy({} as Messages, {
  get: (_, prop) => Reflect.get(getEnGB(), prop),
  has: (_, prop) => Reflect.has(getEnGB(), prop),
  ownKeys: () => Reflect.ownKeys(getEnGB()),
  getOwnPropertyDescriptor: (_, prop) => Reflect.getOwnPropertyDescriptor(getEnGB(), prop),
  getPrototypeOf: () => Object.getPrototypeOf(getEnGB()),
});

export default enGB;
