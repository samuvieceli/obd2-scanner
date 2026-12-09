import { api } from "./api";
import { pickExport } from "./file-dialog";
import { historyFileName, type HistoryEntry } from "./history";
import { fmtNum, getLang, t } from "./i18n";
import { canImportVehicleData } from "./recording-owner";
import { emit } from "./store";
import { toast } from "./ui";

export function displayedSize(bytes: number): string {
  return bytes < 1024 ? `${fmtNum(bytes, 0)} B`
    : bytes < 1024 ** 2 ? `${fmtNum(bytes / 1024, 1)} KiB` : `${fmtNum(bytes / 1024 ** 2, 1)} MiB`;
}

export function analysisSizes(item: HistoryEntry): string {
  if (!item.markdownSizes) return "";
  return t("analysis.sizes", { direct: displayedSize(item.markdownSizes.direct) });
}

export async function copyAnalysisText(item: HistoryEntry) {
  if (!canImportVehicleData()) return;
  const text = await api.historyReadAnalysis(item.id, getLang() === "pt-BR");
  await navigator.clipboard.writeText(text);
  emit("history");
  toast(t("analysis.copied"), "ok");
}

/**
 * "Ask an AI": the recording's Markdown (made with the privacy chosen in
 * Settings) behind a ready question in plain language, on the clipboard,
 * for the person to paste into the AI they use.
 */
export async function askAi(item: HistoryEntry) {
  if (!canImportVehicleData()) return;
  const text = await api.historyReadAnalysis(item.id, getLang() === "pt-BR");
  await navigator.clipboard.writeText(`${t("analysis.aiQuestion")}\n\n${text}`);
  emit("history");
  toast(t("analysis.aiCopied"), "ok");
}

export async function saveAnalysisFile(item: HistoryEntry) {
  if (!canImportVehicleData()) return;
  const path = await pickExport(`${historyFileName(item)}-COMPLETO.md`);
  if (!path || !canImportVehicleData()) return;
  await api.historyExportAnalysis(item.id, path, getLang() === "pt-BR");
  emit("history");
  toast(t("common.saved", { path }), "ok");
}
