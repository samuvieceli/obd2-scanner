import { describe, expect, it } from "vitest";
import type { ElmConfig } from "./api";
import {
  adapterPlace,
  cleanProtocol,
  PROTOCOL_MEMORY_MAX,
  rememberedProtocol,
  rememberProtocol,
  validProtocolMemory,
  withRememberedProtocol,
} from "./protocolmemory";

const config: ElmConfig = { command_timeout_ms: 2000, reset_timeout_ms: 5000, search_timeout_ms: 15000, protocol: "0", elm_timeout_hex: "", multi_pid: true };
const com3 = adapterPlace({ kind: "serial", port: "COM3", baud_rate: 38400 });

describe("remembered protocol", () => {
  it("identifies the adapter before connecting, never in the demo", () => {
    expect(com3).toBe("serial:COM3");
    expect(adapterPlace({ kind: "serial", port: "COM3", baud_rate: 0 })).toBe(com3);
    expect(adapterPlace({ kind: "tcp", host: "192.168.0.10", port: 35000 })).toBe("tcp:192.168.0.10:35000");
    expect(adapterPlace({ kind: "ble", id: "AA:BB", name: "IOS-Vlink" })).toBe("ble:AA:BB");
    expect(adapterPlace({ kind: "demo" })).toBeNull();
    expect(adapterPlace({ kind: "serial", port: " ", baud_rate: 0 })).toBeNull();
  });

  it("keeps only real protocol numbers", () => {
    expect(cleanProtocol("A7")).toBe("7");
    expect(cleanProtocol(" 6 ")).toBe("6");
    for (const bad of ["", "0", "A0", "?", "67", "D", undefined, null]) expect(cleanProtocol(bad)).toBeNull();
  });

  it("is kept per car profile and adapter", () => {
    let memory = rememberProtocol({}, "onix", com3, "A7");
    expect(rememberedProtocol(memory, "onix", com3)).toBe("7");
    // Another car on the same adapter, or the same car on another adapter: nothing yet.
    expect(rememberedProtocol(memory, "compass", com3)).toBe("");
    expect(rememberedProtocol(memory, "onix", "serial:COM4")).toBe("");
    memory = rememberProtocol(memory, "compass", com3, "6");
    expect(rememberedProtocol(memory, "onix", com3)).toBe("7");
    expect(rememberedProtocol(memory, "compass", com3)).toBe("6");
  });

  it("is not kept without an adapter, a profile or a known protocol", () => {
    const memory = {};
    expect(rememberProtocol(memory, "onix", null, "A7")).toBe(memory);
    expect(rememberProtocol(memory, "", com3, "A7")).toBe(memory);
    expect(rememberProtocol(memory, "onix", com3, "")).toBe(memory);
    expect(rememberProtocol(memory, "onix", com3, "?")).toBe(memory);
  });

  it("is sent only when the protocol is automatic", () => {
    const memory = rememberProtocol({}, "onix", com3, "A7");
    expect(withRememberedProtocol(config, memory, "onix", com3).remembered_protocol).toBe("7");
    expect(withRememberedProtocol({ ...config, protocol: "6" }, memory, "onix", com3).remembered_protocol).toBe("");
    expect(withRememberedProtocol(config, memory, "onix", null).remembered_protocol).toBe("");
    expect(withRememberedProtocol(config, {}, "onix", com3).remembered_protocol).toBe("");
    // The form itself is not changed.
    expect(config).not.toHaveProperty("remembered_protocol");
  });

  it("keeps the newest entries when full", () => {
    let memory = {};
    for (let i = 0; i <= PROTOCOL_MEMORY_MAX; i++) memory = rememberProtocol(memory, `car${i}`, com3, "6");
    expect(Object.keys(memory)).toHaveLength(PROTOCOL_MEMORY_MAX);
    expect(rememberedProtocol(memory, "car0", com3)).toBe("");
    expect(rememberedProtocol(memory, `car${PROTOCOL_MEMORY_MAX}`, com3)).toBe("6");
  });

  it("drops damaged entries and entries of deleted car profiles", () => {
    const raw = { "onix\nserial:COM3": "A7", "gone\nserial:COM3": "6", "onix\nble:x": "?", "onix": "6", "onix\na\nb": "6", "onix\ntcp:h:1": 7 };
    expect(validProtocolMemory(raw, ["onix"])).toEqual({ "onix\nserial:COM3": "7" });
    expect(validProtocolMemory(null, ["onix"])).toEqual({});
    expect(validProtocolMemory(["6"], ["onix"])).toEqual({});
  });
});
