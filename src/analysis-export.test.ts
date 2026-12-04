import { beforeEach, expect, it, vi } from "vitest";
import { offerAnalysis } from "./analysis-export";

const mocks = vi.hoisted(() => ({
  ask: vi.fn(),
  list: vi.fn(),
  create: vi.fn(),
  canSave: vi.fn(),
  toast: vi.fn(),
}));

vi.mock("@tauri-apps/plugin-dialog", () => ({ ask: mocks.ask }));
vi.mock("./api", () => ({ api: { historyList: mocks.list, historyCreateAnalysis: mocks.create } }));
vi.mock("./file-dialog", () => ({ pickExport: vi.fn() }));
vi.mock("./i18n", () => ({ t: (key: string) => key, getLang: () => "pt-BR", fmtNum: String }));
vi.mock("./prefs", () => ({ prefs: () => ({ profiles: [{ id: "car" }, { id: "other" }] }) }));
vi.mock("./recording-diagnostics", () => ({ diagnosticsSaved: vi.fn() }));
vi.mock("./recording-owner", () => ({ canImportVehicleData: mocks.canSave }));
vi.mock("./store", () => ({ emit: vi.fn() }));
vi.mock("./ui", () => ({ toast: mocks.toast, errorText: String }));

const record = { id: "recording:r", kind: "recording", vehicle: { profileId: "car" } };
const diary = { id: "debug:d", kind: "debug", vehicle: { profileId: "car" } };

beforeEach(() => {
  vi.resetAllMocks();
  mocks.canSave.mockReturnValue(true);
  mocks.create.mockResolvedValue({ analysisSizes: { compact: 20, complete: 40 } });
});

it.each([
  ["recording", "r", record, "debug", "d"],
  ["debug", "d", diary, "recording", "r"],
] as const)("combines overlapping captures when %s stops first", async (first, firstId, entry, last, lastId) => {
  mocks.list.mockResolvedValueOnce([entry]).mockResolvedValue([record, diary]);
  mocks.ask.mockResolvedValueOnce(true).mockResolvedValue(false);
  await offerAnalysis(first, firstId, lastId);
  expect(mocks.create).not.toHaveBeenCalled();
  await offerAnalysis(last, lastId);
  expect(mocks.create).toHaveBeenCalledExactlyOnceWith("recording:r", "debug:d", true);
});

it("offers the finished individual capture when the other belongs to a different car", async () => {
  mocks.list.mockResolvedValueOnce([record]).mockResolvedValue([
    record, { ...diary, vehicle: { profileId: "other" } },
  ]);
  mocks.ask.mockResolvedValueOnce(true).mockResolvedValueOnce(true).mockResolvedValue(false);
  await offerAnalysis("recording", "r", "d");
  await offerAnalysis("debug", "d");
  expect(mocks.create).toHaveBeenCalledExactlyOnceWith(null, "debug:d", true);
});

it("does not check history or generate while saving is blocked", async () => {
  mocks.canSave.mockReturnValue(false);
  await offerAnalysis("recording", "r");
  expect(mocks.list).not.toHaveBeenCalled();
});
