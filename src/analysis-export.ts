import { api } from "./api";
import { pickExport } from "./file-dialog";
import { historyFileName, type HistoryEntry } from "./history";
import { fmtNum, getLang, t } from "./i18n";
import { historyExportBlockReason } from "./recording-owner";
import { historyReadGuard } from "./history-lifetime";
import { privacyRevision } from "./privacy";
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
  const current = historyReadGuard(item.id);
  const revision = privacyRevision();
  const blocked = historyExportBlockReason(item.vehicle.demo);
  if (blocked) {
    toast(blocked, "info");
    return;
  }
  const text = await api.historyReadAnalysis(item.id, getLang() === "pt-BR");
  if (!current() || revision !== privacyRevision()) return;
  const blockedAfter = historyExportBlockReason(item.vehicle.demo);
  if (blockedAfter) {
    toast(blockedAfter, "info");
    return;
  }
  await navigator.clipboard.writeText(text);
  emit("history");
  toast(t("analysis.copied"), "ok");
}

/**
 * "Ask an AI": a ready question followed by the recording's Markdown.
 * The Markdown itself states which privacy policy was applied.
 */
export async function askAi(item: HistoryEntry) {
  const current = historyReadGuard(item.id);
  const revision = privacyRevision();
  const blocked = historyExportBlockReason(item.vehicle.demo);
  if (blocked) {
    toast(blocked, "info");
    return;
  }
  const text = await api.historyReadAnalysis(item.id, getLang() === "pt-BR");
  if (!current() || revision !== privacyRevision()) return;
  const blockedAfter = historyExportBlockReason(item.vehicle.demo);
  if (blockedAfter) {
    toast(blockedAfter, "info");
    return;
  }
  await navigator.clipboard.writeText(`${t("analysis.aiQuestion")}\n\n${text}`);
  emit("history");
  toast(t("analysis.aiCopied"), "ok");
}

export async function saveAnalysisFile(item: HistoryEntry) {
  const current = historyReadGuard(item.id);
  const revision = privacyRevision();
  const blocked = historyExportBlockReason(item.vehicle.demo);
  if (blocked) {
    toast(blocked, "info");
    return;
  }
  const path = await pickExport(`${historyFileName(item)}-COMPLETO.md`);
  if (!path) return;
  if (!current() || revision !== privacyRevision()) return;
  const blockedAfter = historyExportBlockReason(item.vehicle.demo);
  if (blockedAfter) {
    toast(blockedAfter, "info");
    return;
  }
  await api.historyExportAnalysis(item.id, path, getLang() === "pt-BR");
  emit("history");
  toast(t("common.saved", { path }), "ok");
}
