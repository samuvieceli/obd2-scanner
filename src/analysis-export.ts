import { api } from "./api";
import { pickExport } from "./file-dialog";
import { historyFileName, type HistoryEntry } from "./history";
import { fmtNum, getLang, t } from "./i18n";
import { canImportVehicleData } from "./recording-owner";
import { emit } from "./store";
import { toast } from "./ui";

export type AnalysisMdFormat = "direct" | "code";

export function displayedSize(bytes: number): string {
  return bytes < 1024 ? `${fmtNum(bytes, 0)} B`
    : bytes < 1024 ** 2 ? `${fmtNum(bytes / 1024, 1)} KiB` : `${fmtNum(bytes / 1024 ** 2, 1)} MiB`;
}

export function analysisSizes(item: HistoryEntry): string {
  if (!item.markdownSizes) return "";
  return t("analysis.sizes", {
    direct: displayedSize(item.markdownSizes.direct),
    code: displayedSize(item.markdownSizes.code),
  });
}

export async function copyAnalysisText(item: HistoryEntry, format: AnalysisMdFormat) {
  if (!canImportVehicleData()) return;
  const text = await api.historyReadAnalysis(item.id, format, getLang() === "pt-BR");
  await navigator.clipboard.writeText(text);
  emit("history");
  toast(t("analysis.copied", { format: t(`analysis.${format}`) }), "ok");
}

export async function saveAnalysisFile(item: HistoryEntry, format: AnalysisMdFormat) {
  if (!canImportVehicleData()) return;
  const suffix = format === "direct" ? "COMPLETO_DIRETO" : "COMPLETO_CODIGO";
  const path = await pickExport(`${historyFileName(item)}-${suffix}.md`);
  if (!path || !canImportVehicleData()) return;
  await api.historyExportAnalysis(item.id, format, path, getLang() === "pt-BR");
  emit("history");
  toast(t("common.saved", { path }), "ok");
}
