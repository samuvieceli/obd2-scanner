import { ask } from "@tauri-apps/plugin-dialog";
import { api } from "./api";
import { pickExport } from "./file-dialog";
import type { HistoryEntry } from "./history";
import { fmtNum, getLang, t } from "./i18n";
import { prefs } from "./prefs";
import { diagnosticsSaved } from "./recording-diagnostics";
import { canImportVehicleData } from "./recording-owner";
import { emit } from "./store";
import { errorText, toast } from "./ui";

type Source = "recording" | "debug";
type Sources = Partial<Record<Source, string>>;
let waiting: { sources: Required<Sources>; next: Source } | undefined;
let queue = Promise.resolve();

function displayedSize(bytes: number): string {
  return bytes < 1024 ? `${fmtNum(bytes, 0)} B`
    : bytes < 1024 ** 2 ? `${fmtNum(bytes / 1024, 1)} KiB` : `${fmtNum(bytes / 1024 ** 2, 1)} MiB`;
}

export function analysisSizes(item: HistoryEntry): string {
  if (!item.analysisSizes) return "";
  return t("analysis.sizes", {
    compact: displayedSize(item.analysisSizes.compact),
    complete: displayedSize(item.analysisSizes.complete),
  });
}

export async function copyAnalysis(item: HistoryEntry, complete: boolean) {
  if (!canImportVehicleData()) return;
  const suffix = complete ? "COMPLETO" : "COMPACTO";
  const path = await pickExport(`OBD2-${item.id.slice("analysis:".length)}-${suffix}.md`);
  if (!path || !canImportVehicleData()) return;
  await api.historyExportAnalysis(item.id, complete, path);
  toast(t("common.saved", { path }), "ok");
}

async function generate(sources: Sources) {
  if (sources.recording) await diagnosticsSaved();
  if (!canImportVehicleData()) return;
  const item = await api.historyCreateAnalysis(sources.recording ?? null, sources.debug ?? null, getLang() === "pt-BR");
  emit("history");
  const sizes = analysisSizes(item);
  toast(sizes, "ok");
  if (await ask(t("analysis.copyQuestion", { sizes }), {
    title: t("archive.analysis"), okLabel: t("archive.copySave"), cancelLabel: t("archive.notNow"),
  })) {
    await copyAnalysis(item, false);
    await copyAnalysis(item, true);
  }
}

export async function promptSavedAnalysis(item: HistoryEntry) {
  if (item.kind !== "recording" && item.kind !== "debug") return;
  if (!canImportVehicleData() || !item.vehicle.profileId) return;
  if (await ask(t("analysis.generateQuestion"), {
    title: t("archive.analysis"), okLabel: t("analysis.generate"), cancelLabel: t("archive.notNow"),
  })) await generate({ [item.kind]: item.id });
}

/** Queue the prompts if recording and debug are stopped close together. */
export function offerAnalysis(kind: Source, id: string, otherActive?: string): Promise<void> {
  const offer = async () => {
    if (!canImportVehicleData()) return;
    const fullId = `${kind}:${id}`;
    const item = (await api.historyList()).find((entry) => entry.id === fullId);
    if (!item?.vehicle.profileId || !prefs().profiles.some((p) => p.id === item.vehicle.profileId)) return;
    if (waiting?.next === kind) {
      const pending = waiting;
      waiting = undefined;
      if (pending.sources[kind] === fullId) {
        const history = await api.historyList();
        if (Object.values(pending.sources).every((source) => history.some((entry) =>
          entry.id === source && entry.vehicle.profileId === item.vehicle.profileId))) {
          await generate(pending.sources);
          return;
        }
      }
    }
    if (otherActive && await ask(t("analysis.togetherQuestion"), {
      title: t("archive.analysis"), okLabel: t("analysis.together"), cancelLabel: t("analysis.onlyFinished"),
    })) {
      waiting = kind === "recording"
        ? { sources: { recording: fullId, debug: `debug:${otherActive}` }, next: "debug" }
        : { sources: { recording: `recording:${otherActive}`, debug: fullId }, next: "recording" };
      toast(t("analysis.waiting"), "info");
      return;
    }
    await promptSavedAnalysis(item);
  };
  queue = queue.then(offer).catch((error) => { toast(errorText(error), "error"); });
  return queue;
}
