import { api, type PrivacyStatus } from "./api";
import { emit } from "./store";

/**
 * The privacy switch of Settings, kept here so names of saved files can
 * follow it without asking the program each time. Starts as "private" (the
 * safe side) until the real choice is read.
 */
let current: "private" | "full" = "private";

export function exportPrivacy(): "private" | "full" {
  return current;
}

let revision = 0;
// Rust owns the publication revision. The UI counter also tracks local invalidations.
let backendRevision = 0;
export const exportPolicy = () => ({ expectedPrivacy: current, privacyRevision: backendRevision });
let changeUnknown = false;
let pending = false;
let saving = false;
const observers = new Set<() => void>();
export const privacyPending = () => pending;
export const privacySaving = () => saving;
export const privacyRevision = () => revision;

export function onPrivacyChange(observer: () => void) {
  observers.add(observer);
  return () => observers.delete(observer);
}

function notify() {
  for (const f of observers) f();
}

export function setExportPrivacy(privacy: "private" | "full") {
  ++revision;
  current = privacy;
  changeUnknown = false;
  pending = false;
  notify();
}

function applyStatus(status: PrivacyStatus) {
  changeUnknown = false;
  backendRevision = status.privacyRevision;
  pending = status.pending || !status.diaryConfirmed || status.persisted !== status.effective;
  current = !pending && status.effective === "full" ? "full" : "private";
  notify();
}

export async function loadExportPrivacy() {
  if (saving) return;
  const read = revision;
  try {
    const status = await api.getPrivacy();
    if (read === revision && !(changeUnknown && status.effective === "full")) applyStatus(status);
  } catch {
    if (read === revision) {
      current = "private";
      pending = true;
      notify();
    }
  }
}

export async function changeExportPrivacy(next: "private" | "full") {
  if (saving || (pending && next === "full")) return;
  ++revision;
  saving = true;
  current = "private";
  notify();
  emit("history");
  try {
    applyStatus(await api.setPrivacy(next));
  } catch (error) {
    // Unknown completion: never promote a failed request to Full on a late read.
    const actual = await api.getPrivacy().catch(() => null);
    if (actual?.effective === "private") applyStatus(actual);
    else changeUnknown = pending = true;
    throw error;
  } finally {
    saving = false;
    notify();
    emit("history");
  }
}

// Private reports: the same idea as the AI filter in crates/obd-ai/src/privacy.rs.
// The fields that hold a VIN are left out by the report itself; a copy of a VIN
// (or of a profile name) inside a free text such as the control unit name,
// the calibration or an event is replaced here.

/** Device labels can be arbitrary user text. Retain only known technical tokens. */
export function privateAdapter(label: string): string {
  const version = /^ELM327(?: v\d{1,2}\.\d{1,2}[a-z]?)?(?= |$)/i.exec(label)?.[0] ?? "ELM327";
  const transport = /(?:^|\()(BLE|USB|TCP|Serial|Wi-Fi|Bluetooth)(?=[ )]|$)/i.exec(label)?.[1];
  return transport ? version + " (" + transport + ")" : version;
}

const VIN_WORDS = new Set(["vin", "vins", "chassis", "chassi"]);
/** Shortest piece of a VIN hidden in texts (as in privacy.rs). */
const MIN_VIN_PART = 6;
/** Shortest name hidden anywhere as a whole word (as in privacy.rs). */
const MIN_NAME_LEN = 4;
/** Shortest name hidden in strictly delimited contexts (as in privacy.rs). */
const MIN_SHORT_NAME_LEN = 2;
/** Shaped like a VIN: 17 letters and digits without I, O and Q, with at least one digit and one letter. */
const VIN_SHAPE = /(?<![A-Za-z0-9])(?=[A-HJ-NPR-Z0-9]*\d)(?=[A-HJ-NPR-Z0-9]*[A-HJ-NPR-Z])[A-HJ-NPR-Z0-9]{17}(?![A-Za-z0-9])/gi;
const TECHNICAL_PREFIXES = new Set([
  "ISO", "SAE", "KWP", "OBD", "CAN", "ECU", "ECM", "TCM", "ABS", "BCM", "PID", "DID", "DTC",
  "ELM", "STN", "USB", "COM", "BLE", "TCP", "UDP", "MAC", "ERR", "RFC", "UTC", "CSV", "PDF",
  "API", "APP", "LOG", "SIM", "WIN", "OSX",
]);
const KNOWN_GATT_UUIDS = new Set([
  "E7810A71-73AE-499D-8C15-FAA9AEF0C3F2",
  "BEF8D6C9-9C21-4C9E-B632-BD58C1009F9F",
  "6E400001-B5A3-F393-E0A9-E50E24DCCA9E",
  "49535343-FE7D-4AE5-8FA9-9FAFD205E455",
  "0000FE59-0000-1000-8000-00805F9B34FB",
  "00001530-1212-EFDE-1523-785FEABCD123",
  "F000FFC0-0451-4000-B000-000000000000",
  "0000FEF5-0000-1000-8000-00805F9B34FB",
  "1D14D6EE-FD63-4FA1-BFA4-8F47B42119F0",
  "00060000-F8CE-11E4-ABF4-0002A5D5C51B",
  "8D53DC1D-1DB7-4CD3-868B-8A527460AA84",
  "8EC90001-F315-4F60-9FB8-838830DAEA50",
  "DA2E7828-FBCE-4E01-AE9E-261174997C48",
]);
const sameCase = (s: string) => s === s.toUpperCase() || s === s.toLowerCase();
const isStandardBtUuid = (u: string) =>
  /^[0-9a-f]{8}-0000-1000-8000-00805f9b34fb$/i.test(u) || KNOWN_GATT_UUIDS.has(u.toUpperCase());
const isValidIpv4 = (ip: string) => ip.split(".").every((part) => {
  const n = Number(part);
  return /^(?:0|[1-9]\d{0,2})$/.test(part) && n >= 0 && n <= 255;
});
const USER_PATH_RE = /(?<prefix>[A-Z]:(?:\\{1,2}|\/)(?:Users|Documents and Settings)(?:\\{1,2}|\/)|(?<![A-Za-z0-9._-])\/(?:home|Users)\/)(?:(?<spaced>[^\\/"'\r\n,;]+)(?=[\\/])|(?<plain>(?:[^\\/\s"'.,;)\r\n]|\.(?=\w))+))/gi;
const PLATE_RE = /(?<![A-Za-z0-9])([A-Za-z]{3})(-?\d{4}|\d[A-Za-z]\d{2})(?![A-Za-z0-9])/g;
const MAC_UUID_RE = /(?<![A-Za-z0-9])(?:(?:[a-f\d]{2}[:-]){5}[a-f\d]{2}|dev_(?:[a-f\d]{2}_){5}[a-f\d]{2}|[a-f\d]{8}-(?:[a-f\d]{4}-){3}[a-f\d]{12})(?![A-Za-z0-9])/gi;
const BLE_HEX_RE = /(?<![A-Za-z0-9])(BLE )([a-f\d]{12})(?![A-Za-z0-9])/gi;
const BTHENUM_HEX_RE = /(?<![a-f\d-])(?!0{12})[a-f\d]{12}(?![a-f\d-])/gi;

function hideIpv6(text: string, marker: string): string {
  return text.replace(/(?<![\da-f:])[\da-f]*:[\da-f:.]*:[\da-f:.]*(?:%[\w-]+)?/gi, (match) => {
    const ip = match.replace(/\.+$/, "");
    try {
      new URL("http://[" + ip.split("%")[0] + "]/");
      return marker + match.slice(ip.length);
    } catch {
      return match;
    }
  });
}
const IPV4_RE = /(?<![A-Za-z0-9.])((?:\d{1,3}\.){3}\d{1,3})(?![A-Za-z0-9.])/g;

function keyWords(key: string): string[] {
  return key.replace(/([a-z0-9])([A-Z])/g, "$1 $2").toLowerCase().split(/[^a-z0-9]+/).filter(Boolean);
}

function isVinKey(key: string): boolean {
  const words = keyWords(key);
  return words.some((w) => VIN_WORDS.has(w)) || (words.includes("identification") && words.includes("number"));
}

/** Every text kept under a VIN field anywhere in `v` (each control unit can report its own). */
export function vinsIn(v: unknown, out = new Set<string>(), underVin = false): Set<string> {
  return textsUnder(v, isVinKey, out, underVin);
}

const sensitive = new Set("serial plant plate placa profile owner proprietario nome latitude longitude lat lon lng location geolocation coordinates coordinate gps route track".split(" "));
function sensitiveNamesIn(source: unknown) {
  return textsUnder(source, key => keyWords(key).some(word => sensitive.has(word)));
}

function textsUnder(v: unknown, matches: (key: string) => boolean, out = new Set<string>(), underVin = false): Set<string> {
  if (typeof v === "string") {
    if (underVin && v.trim()) out.add(v.trim());
  } else if (Array.isArray(v)) {
    for (const x of v) textsUnder(x, matches, out, underVin);
  } else if (v && typeof v === "object") {
    const map = v as Record<string, unknown>;
    // {"key": "vin", "value": "9BW..."} (identity lists).
    if (typeof map.key === "string" && matches(map.key)) textsUnder(map.value, matches, out, true);
    for (const [k, x] of Object.entries(map)) {
      // VIN info is read field by field, like in crates/obd-ai/src/privacy.rs:
      // its make, country and year are not secret.
      const vinInfo = (k === "vinInfo" || k === "vin_info") && !!x && typeof x === "object";
      textsUnder(x, matches, out, underVin || (matches(k) && !vinInfo));
    }
  }
  return out;
}

const escapeRe = (s: string) => s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
const fold = (s: string) => s.normalize("NFD").replace(/\p{M}/gu, "").normalize("NFC");
const escapeHtml = (s: string) => s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;").replace(/'/g, "&#39;");

/**
 * A function that hides the private texts of a report: the VINs found in
 * `source` (and their last 8 characters), anything shaped like a VIN, and the
 * `names` (profile name, plate) as whole words of 4+ letters or digits, with
 * or without accents, in any letter case, also as escaped HTML.
 */
export function privateTextFilter(source: unknown, names: (string | null | undefined)[], marker: string): (s: string) => string {
  const pieces = new Set<string>();
  const spacedVins: RegExp[] = [];
  for (const vin of vinsIn(source)) {
    const clean = vin.replace(/[^A-Za-z0-9]/g, "");
    if (clean.length >= MIN_VIN_PART) pieces.add(escapeRe(clean));
    if (clean.length >= 17) {
      pieces.add(escapeRe(clean.slice(-8)));
      spacedVins.push(new RegExp(clean.split("").map(escapeRe).join("[\\s-]*"), "gi"));
    }
  }
  const words = new Set<string>();
  const shortWords = new Set<string>();
  for (const name of [...names, ...sensitiveNamesIn(source)]) {
    const clean = name?.normalize("NFC").trim() ?? "";
    const alnumLen = clean.replace(/[^\p{L}\p{N}]/gu, "").length;
    if (alnumLen < MIN_SHORT_NAME_LEN) continue;
    const target = alnumLen >= MIN_NAME_LEN ? words : shortWords;
    for (const form of [fold(clean), escapeHtml(fold(clean))]) {
      target.add(escapeRe(form).replace(/\p{L}/gu, "$&\\p{M}*").replace(/\s+/g, "\\s+"));
    }
  }
  const byLength = (set: Set<string>) => [...set].sort((a, b) => b.length - a.length).join("|");
  const anywhere = pieces.size ? new RegExp(byLength(pieces), "gi") : null;
  const whole = words.size ? new RegExp(`(?<![\\p{L}\\p{M}\\p{N}])(?:${byLength(words)})(?![\\p{L}\\p{M}\\p{N}])`, "giu") : null;
  const shortDelimited = shortWords.size ? new RegExp(`(?<![\\p{L}\\p{M}\\p{N}])(?:${byLength(shortWords)})(?![\\p{L}\\p{M}\\p{N}])`, "giu") : null;
  return (s: string) => {
    let out = s.normalize("NFD");
    if (whole) out = out.replace(whole, marker);
    if (shortDelimited) out = out.replace(shortDelimited, (word, start, text) => {
      const end = start + word.length;
      const delimiter = /[_\\/:=-]/;
      return text.trim() === word || delimiter.test(text[start - 1] ?? "") || delimiter.test(text[end] ?? "")
        || /^\.[a-z0-9]/i.test(text.slice(end, end + 2)) ? marker : word;
    });
    out = out.normalize("NFC");
    if (/BTHENUM/i.test(out)) out = out.replace(BTHENUM_HEX_RE, hex => hex.slice(0, 6) + "xxxxxx");
    if (anywhere) out = out.replace(anywhere, marker);
    for (const re of spacedVins) out = out.replace(re, marker);
    return hideIpv6(out, marker)
      .replace(VIN_SHAPE, marker)
      .replace(PLATE_RE, (full, pfx: string, rest: string) => {
        const letters = pfx + (/[A-Za-z]/.test(rest[1] ?? "") ? rest[1] : "");
        if (!sameCase(letters) || TECHNICAL_PREFIXES.has(pfx.toUpperCase())) return full;
        return marker;
      })
      .replace(USER_PATH_RE, (full, prefix: string, spaced?: string, plain?: string) => {
        const name = spaced ?? plain ?? "";
        if (!name || (/Users/i.test(prefix) && /^public$/i.test(name))) return full;
        return prefix + marker;
      })
      .replace(BLE_HEX_RE, (_, pfx: string, hex: string) => pfx + hex.slice(0, 6) + "xxxxxx")
      .replace(MAC_UUID_RE, (match) => (match.length === 36 && isStandardBtUuid(match) ? match : marker))
      .replace(IPV4_RE, (ip) => (isValidIpv4(ip) ? marker : ip));
  };
}

/** `html` with `hide` applied to its texts only (never inside tags or attributes). */
export function hideInHtml(html: string, hide: (s: string) => string): string {
  return html.split(/(<[^>]*>)/).map((part, i) => (i % 2 ? part : hide(part))).join("");
}
