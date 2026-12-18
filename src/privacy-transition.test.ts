import { describe, it, expect, vi } from "vitest";
import { api } from "./api";
import { changeExportPrivacy, exportPrivacy, loadExportPrivacy, privacyPending } from "./privacy";

vi.mock("./api", () => ({ api: { getPrivacy: vi.fn(), setPrivacy: vi.fn() } }));
const full = { effective: "full", persisted: "full", pending: false, diaryConfirmed: true } as const;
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
});
