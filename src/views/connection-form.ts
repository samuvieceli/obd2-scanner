// Connection screen: the form (adapter kind, port, timeouts) and how it is
// remembered between runs. Damaged or older saved forms are repaired field
// by field.
import type { ElmConfig } from "../api";
import { isRecord, readText, writeJson } from "../storage";

/** Clone failures the demo can imitate (see simulator.rs). */
export const DEMO_FAULTS = ["hang", "reset", "freeze", "drop", "dtc"] as const;
export type Kind = "demo" | "serial" | "tcp" | "ble";

export interface Form {
  kind: Kind;
  port: string;
  baud: number;
  host: string;
  tcpPort: number;
  bleId: string;
  bleName: string;
  quirky: boolean;
  config: ElmConfig;
}

export const DEFAULT_FORM: Form = {
  kind: "demo",
  port: "",
  baud: 0,
  host: "192.168.0.10",
  tcpPort: 35000,
  bleId: "",
  bleName: "",
  quirky: false,
  config: { command_timeout_ms: 2000, reset_timeout_ms: 5000, search_timeout_ms: 15000, protocol: "0", elm_timeout_hex: "", multi_pid: true },
};

export const PROTOCOLS: [string, string][] = [
  ["1", "SAE J1850 PWM (41.6 kbaud)"],
  ["2", "SAE J1850 VPW (10.4 kbaud)"],
  ["3", "ISO 9141-2"],
  ["4", "ISO 14230-4 KWP (5 baud init)"],
  ["5", "ISO 14230-4 KWP (fast init)"],
  ["6", "ISO 15765-4 CAN (11 bit, 500 kbaud)"],
  ["7", "ISO 15765-4 CAN (29 bit, 500 kbaud)"],
  ["8", "ISO 15765-4 CAN (11 bit, 250 kbaud)"],
  ["9", "ISO 15765-4 CAN (29 bit, 250 kbaud)"],
];

/** Keep recognized settings from other versions and recover damaged fields individually. */
export function parseConnectionForm(raw: unknown): Form {
  const form = isRecord(raw) ? raw : {};
  const config = isRecord(form.config) ? form.config : {};
  const defaults = DEFAULT_FORM.config;
  const text = (v: unknown, fallback: string) => typeof v === "string" ? v : fallback;
  const integer = (v: unknown, min: number, max: number, fallback: number) =>
    typeof v === "number" && Number.isInteger(v) && v >= min && v <= max ? v : fallback;
  return {
    kind: form.kind === "serial" || form.kind === "tcp" || form.kind === "ble" ? form.kind : DEFAULT_FORM.kind,
    port: text(form.port, DEFAULT_FORM.port),
    baud: integer(form.baud, 0, 0xffffffff, DEFAULT_FORM.baud),
    host: text(form.host, DEFAULT_FORM.host),
    tcpPort: integer(form.tcpPort, 1, 65535, DEFAULT_FORM.tcpPort),
    bleId: text(form.bleId, DEFAULT_FORM.bleId),
    bleName: text(form.bleName, DEFAULT_FORM.bleName),
    quirky: typeof form.quirky === "boolean" ? form.quirky : DEFAULT_FORM.quirky,
    config: {
      command_timeout_ms: integer(config.command_timeout_ms, 1, 60_000, defaults.command_timeout_ms),
      reset_timeout_ms: integer(config.reset_timeout_ms, 1, 60_000, defaults.reset_timeout_ms),
      search_timeout_ms: integer(config.search_timeout_ms, 1, 60_000, defaults.search_timeout_ms),
      protocol: typeof config.protocol === "string" && /^A?[0-9A-C]$/.test(config.protocol) ? config.protocol : defaults.protocol,
      elm_timeout_hex: typeof config.elm_timeout_hex === "string" && /^[0-9a-f]{2}$/i.test(config.elm_timeout_hex) ? config.elm_timeout_hex : defaults.elm_timeout_hex,
      multi_pid: typeof config.multi_pid === "boolean" ? config.multi_pid : defaults.multi_pid,
    },
  };
}

export function loadForm(): Form {
  try {
    const v = readText("connectionForm");
    if (v) return parseConnectionForm(JSON.parse(v));
  } catch {
    /* damaged: start from the default */
  }
  return structuredClone(DEFAULT_FORM);
}

export function saveForm(f: Form) {
  if (f.kind === "demo") return;
  writeJson("connectionForm", { ...f, quirky: false });
}
