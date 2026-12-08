// Remembered protocol: the OBD protocol that worked last time with the same
// adapter and the same vehicle profile. The connection asks for it first and
// the core falls back to the automatic search when the car does not answer
// (crates/obd-core/src/elm327/discovery.rs, `remembered_protocol`).
import type { ConnectionTarget, ElmConfig } from "./api";

/** "car profile id" + newline + "adapter place" → protocol digit ("7"). */
export type ProtocolMemory = Record<string, string>;

/** Entries kept at most (oldest dropped first). */
export const PROTOCOL_MEMORY_MAX = 50;

/** The adapter as the connection screen knows it before connecting. Demo: none. */
export function adapterPlace(target: ConnectionTarget): string | null {
  switch (target.kind) {
    case "serial":
      return target.port.trim() ? `serial:${target.port.trim()}` : null;
    case "tcp":
      return target.host.trim() ? `tcp:${target.host.trim()}:${target.port}` : null;
    case "ble":
      return target.id.trim() ? `ble:${target.id.trim()}` : null;
    default:
      return null;
  }
}

const memoryKey = (carProfile: string, place: string) => `${carProfile}\n${place}`;

/** One protocol digit 1-9 or A-C; the "A" of "found automatically" is dropped. */
export function cleanProtocol(n: string | null | undefined): string | null {
  const m = /^A?([1-9A-C])$/.exec((n ?? "").trim().toUpperCase());
  return m ? m[1] : null;
}

/** The protocol to ask for first, or "" for the normal automatic search. */
export function rememberedProtocol(memory: ProtocolMemory, carProfile: string, place: string | null): string {
  if (!place) return "";
  return cleanProtocol(memory[memoryKey(carProfile, place)]) ?? "";
}

/** Connection settings with the remembered protocol, only when the protocol is automatic. */
export function withRememberedProtocol(config: ElmConfig, memory: ProtocolMemory, carProfile: string, place: string | null): ElmConfig {
  const remembered = config.protocol === "0" ? rememberedProtocol(memory, carProfile, place) : "";
  return { ...config, remembered_protocol: remembered };
}

/** Memory after a connection found `protocolNumber`; unchanged when nothing to keep. */
export function rememberProtocol(memory: ProtocolMemory, carProfile: string, place: string | null, protocolNumber: string): ProtocolMemory {
  const protocol = cleanProtocol(protocolNumber);
  if (!place || !carProfile || !protocol) return memory;
  const key = memoryKey(carProfile, place);
  if (memory[key] === protocol) return memory;
  // Newest last, so the oldest entries go first when the list is full.
  const entries = Object.entries(memory).filter(([k]) => k !== key);
  entries.push([key, protocol]);
  return Object.fromEntries(entries.slice(-PROTOCOL_MEMORY_MAX));
}

/** Saved memory checked entry by entry; entries of deleted car profiles are dropped. */
export function validProtocolMemory(raw: unknown, carProfiles: readonly string[]): ProtocolMemory {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) return {};
  const out: ProtocolMemory = {};
  for (const [key, value] of Object.entries(raw as Record<string, unknown>)) {
    const [car, place, ...rest] = key.split("\n");
    const protocol = typeof value === "string" ? cleanProtocol(value) : null;
    if (!rest.length && car && place && carProfiles.includes(car) && protocol) out[key] = protocol;
  }
  return Object.fromEntries(Object.entries(out).slice(-PROTOCOL_MEMORY_MAX));
}
