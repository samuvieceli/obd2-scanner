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
  pending = false;
}

function applyStatus(status: PrivacyStatus) {
  pending = status.pending || !status.diaryConfirmed || status.persisted !== status.effective;
  current = !pending && status.effective === "full" ? "full" : "private";
  notify();
}

export async function loadExportPrivacy() {
  if (saving) return;
  const read = revision;
  try {
    const status = await api.getPrivacy();
    if (read === revision && !(pending && status.effective === "full")) applyStatus(status);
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
    else pending = true;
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
/** Shaped like a VIN: 17 letters and digits without I, O and Q, with at least one digit and one letter. */
const VIN_SHAPE = /\b(?=[A-HJ-NPR-Z0-9]*\d)(?=[A-HJ-NPR-Z0-9]*[A-HJ-NPR-Z])[A-HJ-NPR-Z0-9]{17}\b/gi;

function keyWords(key: string): string[] {
  return key.replace(/([a-z0-9])([A-Z])/g, "$1 $2").toLowerCase().split(/[^a-z0-9]+/).filter(Boolean);
}

function isVinKey(key: string): boolean {
  const words = keyWords(key);
  return words.some((w) => VIN_WORDS.has(w)) || (words.includes("identification") && words.includes("number"));
}

/** Every text kept under a VIN field anywhere in `v` (each control unit can report its own). */
export function vinsIn(v: unknown, out = new Set<string>(), underVin = false): Set<string> {
  if (typeof v === "string") {
    if (underVin && v.trim()) out.add(v.trim());
  } else if (Array.isArray(v)) {
    for (const x of v) vinsIn(x, out, underVin);
  } else if (v && typeof v === "object") {
    const map = v as Record<string, unknown>;
    // {"key": "vin", "value": "9BW..."} (identity lists).
    if (typeof map.key === "string" && isVinKey(map.key)) vinsIn(map.value, out, true);
    for (const [k, x] of Object.entries(map)) vinsIn(x, out, underVin || isVinKey(k));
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
  for (const vin of vinsIn(source)) {
    const clean = vin.replace(/[^A-Za-z0-9]/g, "");
    if (clean.length >= MIN_VIN_PART) pieces.add(escapeRe(clean));
    if (clean.length >= 17) pieces.add(escapeRe(clean.slice(-8)));
  }
  const words = new Set<string>();
  for (const name of names) {
    const clean = name?.normalize("NFC").trim() ?? "";
    if (clean.replace(/[^\p{L}\p{N}]/gu, "").length < MIN_NAME_LEN) continue;
    for (const form of [clean, fold(clean)]) {
      words.add(escapeRe(form));
      words.add(escapeRe(escapeHtml(form)));
    }
  }
  const byLength = (set: Set<string>) => [...set].sort((a, b) => b.length - a.length).join("|");
  const anywhere = pieces.size ? new RegExp(byLength(pieces), "gi") : null;
  const whole = words.size ? new RegExp(`(?<![\\p{L}\\p{N}])(?:${byLength(words)})(?![\\p{L}\\p{N}])`, "giu") : null;
  return (s: string) => {
    let out = s.normalize("NFC");
    if (whole) out = out.replace(whole, marker);
    if (anywhere) out = out.replace(anywhere, marker);
    return out.replace(VIN_SHAPE, marker)
      .replace(/\b(?!ISO[- ]?\d{4}\b)[A-Z]{3}[- ]?\d[A-Z0-9]\d{2}\b/gi, marker)
      .replace(/(?:[A-Z]:[\\/](?:Users|Documents and Settings)[\\/]|\/(?:home|Users)\/)[^\\/\s]+/gi, marker)
      .replace(/\b(?:[a-f\d]{2}[:-]){5}[a-f\d]{2}\b|\b[a-f\d]{8}-(?:[a-f\d]{4}-){3}[a-f\d]{12}\b/gi, marker)
      .replace(/\b(?:\d{1,3}\.){3}\d{1,3}\b/g, marker);
  };
}

/** `html` with `hide` applied to its texts only (never inside tags or attributes). */
export function hideInHtml(html: string, hide: (s: string) => string): string {
  return html.split(/(<[^>]*>)/).map((part, i) => (i % 2 ? part : hide(part))).join("");
}
