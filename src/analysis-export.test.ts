import { beforeEach, expect, it, vi } from "vitest";
import { analysisSizes, askAi, copyAnalysisText, saveAnalysisFile } from "./analysis-export";
import type { HistoryEntry } from "./history";

const mocks = vi.hoisted(() => ({
  readAnalysis: vi.fn(),
  exportAnalysis: vi.fn(),
  pickExport: vi.fn(),
  exportBlockReason: vi.fn(),
  toast: vi.fn(),
  writeText: vi.fn(),
}));

vi.mock("./api", () => ({
  api: {
    historyReadAnalysis: mocks.readAnalysis,
    historyExportAnalysis: mocks.exportAnalysis,
  },
}));
vi.mock("./file-dialog", () => ({ pickExport: mocks.pickExport }));
vi.mock("./i18n", async (original) => ({ ...(await original<typeof import("./i18n")>()), t: (key: string, p?: Record<string, unknown>) => `${key}:${JSON.stringify(p ?? {})}`, getLang: () => "pt-BR", fmtNum: String }));
vi.mock("./recording-owner", () => ({ historyExportBlockReason: mocks.exportBlockReason }));
vi.mock("./store", async (original) => ({ ...(await original<typeof import("./store")>()), emit: vi.fn() }));
vi.mock("./ui", () => ({ toast: mocks.toast, errorText: String }));

const entry: HistoryEntry = {
  id: "session:11111111-1111-4111-8111-111111111111",
  kind: "session",
  vehicle: { vin: null, profileId: "car", profileName: "Onix", timeZone: null, demo: false },
  startedAtUnixMs: 1_764_411_673_000,
  endedAtUnixMs: 1_764_411_773_000,
  durationMs: 100_000,
  saved: false,
  revision: 1,
  derivedReady: true,
  markdownSizes: { direct: 2048 },
};

beforeEach(() => {
  vi.resetAllMocks();
  mocks.exportBlockReason.mockReturnValue(null);
  Object.defineProperty(globalThis.navigator, "clipboard", {
    value: { writeText: mocks.writeText },
    configurable: true,
  });
});

it("formats the Markdown size", () => {
  expect(analysisSizes(entry)).toContain("2");
});

it("copies the markdown to clipboard using cached or on-demand read", async () => {
  mocks.readAnalysis.mockResolvedValue("# OBD2 Scanner");
  mocks.writeText.mockResolvedValue(undefined);
  await copyAnalysisText(entry);
  expect(mocks.readAnalysis).toHaveBeenCalledWith(entry.id, true);
  expect(mocks.writeText).toHaveBeenCalledWith("# OBD2 Scanner");
});

it("saves the markdown to the user path", async () => {
  mocks.pickExport.mockResolvedValue("C:\\Exports\\trip-COMPLETO.md");
  await saveAnalysisFile(entry);
  expect(mocks.exportAnalysis).toHaveBeenCalledWith(entry.id, "C:\\Exports\\trip-COMPLETO.md", true);
});

it("blocks export/copy when history export is blocked", async () => {
  mocks.exportBlockReason.mockReturnValue("Bloqueado");
  await copyAnalysisText(entry);
  expect(mocks.readAnalysis).not.toHaveBeenCalled();
  expect(mocks.toast).toHaveBeenCalledWith("Bloqueado", "info");
});

it("revalidates after reading markdown before writing to clipboard", async () => {
  mocks.exportBlockReason.mockReturnValueOnce(null).mockReturnValueOnce("Modo demonstração");
  mocks.readAnalysis.mockResolvedValue("# OBD2 Scanner");
  await copyAnalysisText(entry);
  expect(mocks.readAnalysis).toHaveBeenCalledWith(entry.id, true);
  expect(mocks.writeText).not.toHaveBeenCalled();
  expect(mocks.toast).toHaveBeenCalledWith("Modo demonstração", "info");
});

it("revalidates after choosing export path before exporting markdown", async () => {
  mocks.exportBlockReason.mockReturnValueOnce(null).mockReturnValueOnce("Aguardando carro");
  mocks.pickExport.mockResolvedValue("C:\\Exports\\trip-COMPLETO.md");
  await saveAnalysisFile(entry);
  expect(mocks.exportAnalysis).not.toHaveBeenCalled();
  expect(mocks.toast).toHaveBeenCalledWith("Aguardando carro", "info");
});

it("copies the question with the recording and its original privacy label", async () => {
  const markdown = "# OBD2 Scanner · COMPLETO\n\n**Privacidade aplicada:** Privado\n\nRPM: 820";
  mocks.readAnalysis.mockResolvedValue(markdown);
  mocks.writeText.mockResolvedValue(undefined);
  await askAi(entry);
  expect(mocks.writeText).toHaveBeenCalledWith(`analysis.aiQuestion:{}\n\n${markdown}`);
  expect(mocks.toast).toHaveBeenCalledWith("analysis.aiCopied:{}", "ok");
});

it("does not prepare an AI question when history export is blocked", async () => {
  mocks.exportBlockReason.mockReturnValue("Bloqueado");
  await askAi(entry);
  expect(mocks.readAnalysis).not.toHaveBeenCalled();
  expect(mocks.writeText).not.toHaveBeenCalled();
  expect(mocks.toast).toHaveBeenCalledWith("Bloqueado", "info");
});
