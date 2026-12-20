import { describe, it, expect, vi } from "vitest";
import { api } from "./api";
import { changeExportPrivacy, exportPrivacy, loadExportPrivacy, onPrivacyChange, privacyPending, privateTextFilter, setExportPrivacy } from "./privacy";

vi.mock("./api", () => ({ api: { getPrivacy: vi.fn(), setPrivacy: vi.fn() } }));
const full = { privacyRevision: 1, effective: "full", persisted: "full", pending: false, diaryConfirmed: true } as const;
const safe = { ...full, effective: "private", persisted: "private" } as const;

describe("privacy changes", () => {
  it("ignores late Full reads, disables Full on diary failure, and reconciles explicitly", async () => {
    let release!: () => void;
    vi.mocked(api.getPrivacy).mockReturnValueOnce(new Promise(resolve => { release = () => resolve(full); }));
    const reading = loadExportPrivacy();
    vi.mocked(api.setPrivacy).mockResolvedValueOnce({ ...safe, pending: true, diaryConfirmed: false });
    await changeExportPrivacy("private");
    release();
    await reading;
    expect(exportPrivacy()).toBe("private");
    expect(privacyPending()).toBe(true);
    await changeExportPrivacy("full");
    expect(api.setPrivacy).toHaveBeenCalledTimes(1);
    vi.mocked(api.setPrivacy).mockResolvedValueOnce(safe);
    await changeExportPrivacy("private");
    expect(privacyPending()).toBe(false);
    vi.mocked(api.setPrivacy).mockResolvedValueOnce(full);
    await changeExportPrivacy("full");
    expect(exportPrivacy()).toBe("full");
  });

  it("does not authorize an export from an old response after an IPC failure", async () => {
    vi.mocked(api.getPrivacy).mockResolvedValue(full);
    vi.mocked(api.setPrivacy).mockRejectedValueOnce(new Error("ipc"));
    await expect(changeExportPrivacy("private")).rejects.toThrow("ipc");
    expect(exportPrivacy()).toBe("private");
    expect(privacyPending()).toBe(true);
  });

  it("notifies observers on setExportPrivacy and matches Rust privacy rules", () => {
    let calls = 0;
    const off = onPrivacyChange(() => { calls++; });
    setExportPrivacy("private");
    off();
    expect(calls).toBe(1);

    const hide = privateTextFilter({ vin: "9BWZZZ377VT004251" }, ["Gol", "Ana"], "[oculto]");
    expect(hide("C:\\Users\\John Doe\\file.json")).toBe("C:\\Users\\[oculto]\\file.json");
    expect(hide("C:\\Users\\samue arquivo salvo")).toBe("C:\\Users\\[oculto] arquivo salvo");
    expect(hide("C:\\\\Users\\\\samuel\\\\a.json")).toBe("C:\\\\Users\\\\[oculto]\\\\a.json");
    expect(hide("C:\\Users\\Public\\x")).toBe("C:\\Users\\Public\\x");
    expect(hide("https://example.com/home/about")).toBe("https://example.com/home/about");
    expect(hide("arquivo_BRA2E19.json")).toBe("arquivo_[oculto].json");
    expect(hide("foo_KWP-2000 ECU1A23")).toBe("foo_KWP-2000 ECU1A23");
    expect(hide("dev_AA_BB_CC_DD_EE_FF")).toBe("[oculto]");
    expect(hide("BTHENUM\\{00001101-0000-1000-8000-00805f9b34fb}_LOCALMFG&0002\\7&1&0&001DA568988A_C0"))
      .toBe("BTHENUM\\{00001101-0000-1000-8000-00805f9b34fb}_LOCALMFG&0002\\7&1&0&001DA5xxxxxx_C0");
    expect(hide("BLE 001DA568988A")).toBe("BLE 001DA5xxxxxx");
    expect(hide("id 550E8400-E29B-41D4-A716-446655440000")).toBe("id [oculto]");
    expect(hide("svc E7810A71-73AE-499D-8C15-FAA9AEF0C3F2")).toBe("svc E7810A71-73AE-499D-8C15-FAA9AEF0C3F2");
    expect(hide("192.168.0.10 999.1.2.3 v1.2.3.4")).toBe("[oculto] 999.1.2.3 v1.2.3.4");
    expect(hide("9BW ZZZ 377-VT-004251")).toBe("[oculto]");
    expect(hide("D:\\Dados\\relatorio_gol_2026.pdf")).toBe("D:\\Dados\\relatorio_[oculto]_2026.pdf");
    expect(hide("O gol foi bonito /gol.json")).toBe("O gol foi bonito /[oculto].json");
    expect(hide("C:\\Users\\John.Doe.")).toBe("C:\\Users\\[oculto].");
    expect(hide("::1 fe80::abcd%eth0 010.1.2.3")).toBe("[oculto] [oculto] 010.1.2.3");
    expect(privateTextFilter({ owner: "Joao" }, [], "*")("João Joa\u0303o Joaozinho")).toBe("* * Joaozinho");
    expect(hide("O gol foi bonito")).toBe("O gol foi bonito");
  });
});
