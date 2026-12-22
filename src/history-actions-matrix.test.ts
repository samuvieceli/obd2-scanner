// @vitest-environment happy-dom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { HistoryEntry } from "./history";
import { setLang, t } from "./i18n";
import { FIRST_PROFILE, newProfile, savePrefs } from "./prefs";
import { state } from "./store";

const mocks = vi.hoisted(() => ({
  historyOverview: vi.fn(), historyList: vi.fn(), historyExport: vi.fn(),
  historyExportAnalysis: vi.fn(), historyReadAnalysis: vi.fn(), historyReadReport: vi.fn(),
  historyLoadRecording: vi.fn(), historyRevealPath: vi.fn(), historySave: vi.fn(),
  historyUnsave: vi.fn(), historyDelete: vi.fn(), historyRetryProcessing: vi.fn(),
  getPrivacy: vi.fn(), saveText: vi.fn(), saveReportPdf: vi.fn(),
  pickExport: vi.fn(), revealItemInDir: vi.fn(), confirmSheet: vi.fn(), toast: vi.fn(), writeText: vi.fn(),
}));

vi.mock("./api", () => ({ isTauri: () => false, api: mocks }));
vi.mock("./file-dialog", () => ({ pickExport: mocks.pickExport, pickRecording: vi.fn() }));
vi.mock("@tauri-apps/plugin-opener", () => ({ revealItemInDir: mocks.revealItemInDir }));
vi.mock("./ui", async (orig) => ({ ...(await orig<typeof import("./ui")>()), confirmSheet: mocks.confirmSheet, toast: mocks.toast }));
vi.mock("./views/report", () => ({ buildReportHtml: () => "<html><body>Relatório de teste</body></html>" }));

import { copyCard } from "./share";
import { openReport } from "./views/sessions";
import { setExportPrivacy } from "./privacy";
import { openHistoryReport } from "./history";
import { historySection } from "./views/history";

const realAdapter = {
  transport: "Serial COM3", version: "ELM327 v1.5", protocol: "ISO 15765-4 CAN",
  protocol_number: "6", battery_v: 12.6, supported_pids: [], unsupported_at: [], likely_clone: false,
} as NonNullable<typeof state.adapter>;
const demoAdapter = { ...realAdapter, transport: "Demo (Simulado)" };

const vehicle = { vin: "1HGCM82633A000001", profileId: FIRST_PROFILE, profileName: "Carro teste", timeZone: "UTC", demo: false };
const sessionEntry: HistoryEntry = {
  id: "session:11111111-1111-4111-8111-111111111111", kind: "session", vehicle,
  startedAtUnixMs: 1_764_411_673_000, endedAtUnixMs: 1_764_411_773_000, durationMs: 100_000,
  saved: false, revision: 1, derivedReady: false, derivedFailure: "markdown", markdownSizes: { direct: 1024 },
};
const debugEntry: HistoryEntry = {
  id: "debug:22222222-2222-4222-8222-222222222222", kind: "debug", vehicle: { ...vehicle },
  startedAtUnixMs: 1_764_411_800_000, endedAtUnixMs: 1_764_411_900_000, durationMs: 100_000, saved: true, revision: 1,
};

type Mode = "demo" | "pending" | "off" | "saving" | "disconnected";
function setMode(mode: Mode) {
  state.deletingProfile = false;
  if (mode === "disconnected") {
    state.connection = "disconnected"; state.adapter = null; state.carSave = "pending";
    return;
  }
  state.connection = "connected";
  state.adapter = mode === "demo" ? demoAdapter : realAdapter;
  state.carSave = mode === "demo" ? "off" : mode;
}

const flush = async () => { await Promise.resolve(); await Promise.resolve(); await new Promise((r) => setTimeout(r, 0)); };

async function mountHistory() {
  const offs: (() => void)[] = [];
  const el = historySection(offs);
  document.body.append(el);
  await Promise.resolve();
  await Promise.resolve();
  const select = el.querySelector<HTMLSelectElement>("select");
  if (select && select.value !== `profile:${FIRST_PROFILE}`) {
    select.value = `profile:${FIRST_PROFILE}`;
    select.dispatchEvent(new Event("change"));
  }
  for (const menu of el.querySelectorAll<HTMLDetailsElement>(".auto-item details")) {
    menu.open = true;
    menu.dispatchEvent(new Event("toggle"));
  }
  return { el, cleanup: () => offs.forEach((f) => f()) };
}

function buttonsByLabel(root: ParentNode) {
  const map = new Map<string, HTMLButtonElement[]>();
  for (const btn of root.querySelectorAll<HTMLButtonElement>("button")) {
    const text = btn.textContent?.trim() ?? "";
    map.set(text, [...(map.get(text) ?? []), btn]);
  }
  return map;
}

beforeEach(() => {
  vi.resetAllMocks();
  setLang("pt-BR");
  document.body.innerHTML = "";
  savePrefs({ profiles: [{ ...newProfile("Carro teste", FIRST_PROFILE), vin: vehicle.vin }], activeProfile: FIRST_PROFILE });
  setMode("disconnected");
  mocks.historyOverview.mockResolvedValue({ items: [sessionEntry, debugEntry], quota: null });
  mocks.historyList.mockResolvedValue([sessionEntry, debugEntry]);
  mocks.historyReadAnalysis.mockResolvedValue("# Analise teste");
  mocks.historyReadReport.mockResolvedValue({});
  mocks.historyLoadRecording.mockResolvedValue({ frames: [{ t: 0, values: {} }] });
  mocks.historyRevealPath.mockResolvedValue("C:\\Historico\\item");
  mocks.getPrivacy.mockResolvedValue({ privacyRevision: 7, effective: "private", persisted: "private", pending: false, diaryConfirmed: true });
  mocks.confirmSheet.mockResolvedValue(true);
  Object.defineProperty(globalThis.navigator, "clipboard", { value: { writeText: mocks.writeText.mockResolvedValue(undefined) }, configurable: true });
});

afterEach(() => {
  setMode("disconnected");
  document.body.innerHTML = "";
});

describe("history actions matrix across the 5 connection/privacy states", () => {
  const groups = () => ({
    read: [t("archive.openReport"), t("sessions.openCharts"), t("sessions.replay"), t("archive.openFolder")],
    exp: [t("sessions.csvBr"), t("sessions.csv"), t("sessions.json"), t("analysis.askAi"), t("analysis.copyDirect"), t("analysis.saveDirect"), t("debug.export")],
    mut: [t("archive.retryProcessing"), t("archive.save"), t("archive.unsave"), t("archive.delete")],
  });

  const matrix: [Mode, boolean, boolean, boolean, string][] = [
    ["demo", true, true, true, "demoMode.note"],
    ["pending", false, true, true, "carSave.importBlocked"],
    ["off", false, false, true, "carSave.importBlocked"],
    ["saving", false, false, false, ""],
    ["disconnected", false, false, false, ""],
  ];

  it.each(matrix)("aligns disabled and tooltip in state=%s", async (mode, readOff, expOff, mutOff, reason) => {
    setMode(mode);
    const { el, cleanup } = await mountHistory();
    try {
      const buttons = buttonsByLabel(el);
      const { read, exp, mut } = groups();
      for (const [labels, expected] of [[read, readOff], [exp, expOff], [mut, mutOff]] as const) {
        for (const label of labels) {
          const list = buttons.get(label) ?? [];
          expect(list.length, `missing ${label}`).toBeGreaterThan(0);
          for (const btn of list) {
            expect(btn.disabled, `${mode} · ${label}`).toBe(expected);
            expect(btn.title, `${mode} · ${label}`).toBe(expected ? t(reason) : "");
          }
        }
      }
    } finally {
      cleanup();
    }
  });

  it("allows exporting an earlier real report in carSave=off without mutating History", async () => {
    setMode("off");
    mocks.pickExport.mockResolvedValue("C:\\Exports\\relatorio.html");
    await openHistoryReport({} as Parameters<typeof openHistoryReport>[0], sessionEntry);

    const btns = buttonsByLabel(document.querySelector("dialog")!);
    expect(btns.get(t("sessions.reportPdf"))?.length).toBe(1);
    expect(btns.get(t("sessions.reportHtml"))?.length).toBe(1);
    expect(btns.get(t("analysis.askAi"))?.length).toBe(1);
    expect(btns.get(t("archive.save"))).toBeUndefined();

    btns.get(t("sessions.reportHtml"))![0].click();
    await flush();
    expect(mocks.saveText).toHaveBeenCalledWith("C:\\Exports\\relatorio.html", expect.any(String), { expectedPrivacy: "private", privacyRevision: 7 });
    expect(mocks.historySave).not.toHaveBeenCalled();
  });

  it("discards a real PNG if Demo starts while the canvas encodes", async () => {
    setMode("saving");
    const card = document.createElement("canvas");
    const write = vi.fn();
    Object.defineProperty(navigator.clipboard, "write", { value: write, configurable: true });
    card.toBlob = (callback) => {
      setMode("demo");
      callback(new Blob(["sample"]));
    };
    await copyCard(card, "test");
    expect(state.adapter).toBe(demoAdapter);
    expect(write).not.toHaveBeenCalled();
    expect(mocks.pickExport).not.toHaveBeenCalled();
  });

  it("discards a PNG if privacy changes while the canvas encodes", async () => {
    const card = document.createElement("canvas");
    card.toBlob = (callback) => {
      setExportPrivacy("private");
      callback(new Blob(["sample"]));
    };
    await copyCard(card, "test");
    expect(mocks.pickExport).not.toHaveBeenCalled();
  });

  it.each(["reportHtml", "reportPdf"] as const)("blocks stale %s after a privacy round trip", async (key) => {
    setMode("off");
    setExportPrivacy("full");
    openReport("<html>full</html>", "sample", async () => {});
    mocks.pickExport.mockImplementationOnce(async () => {
      setExportPrivacy("private");
      setExportPrivacy("full");
      return "report";
    });
    buttonsByLabel(document.querySelector("dialog")!).get(t(`sessions.${key}`))![0].click();
    await flush();
    expect(mocks.pickExport).toHaveBeenCalled();
    expect(mocks.saveText).not.toHaveBeenCalled();
    expect(mocks.saveReportPdf).not.toHaveBeenCalled();
    setExportPrivacy("private");
  });

  it("opens report in preview-only mode when carSave=pending and blocks opening completely in Demo", async () => {
    setMode("pending");
    await openHistoryReport({} as Parameters<typeof openHistoryReport>[0], sessionEntry);
    const dialog = document.querySelector("dialog")!;
    const btns = buttonsByLabel(dialog);
    expect(btns.get(t("sessions.reportPdf"))).toBeUndefined();
    expect(btns.get(t("sessions.reportHtml"))).toBeUndefined();
    expect(btns.get(t("analysis.askAi"))).toBeUndefined();
    expect(btns.get(t("archive.save"))).toBeUndefined();
    dialog.remove();

    setMode("demo");
    await openHistoryReport({} as Parameters<typeof openHistoryReport>[0], sessionEntry);
    expect(document.querySelector("dialog")).toBeNull();
  });

  it("revalidates state after async pickExport, confirmSheet and report read", async () => {
    setMode("saving");
    const { el, cleanup } = await mountHistory();
    try {
      const buttons = buttonsByLabel(el);

      mocks.pickExport.mockImplementationOnce(async () => (setMode("demo"), "C:\\Exports\\sessao.csv"));
      buttons.get(t("sessions.csv"))![0].click();
      await flush();
      expect(mocks.historyExport).not.toHaveBeenCalled();
      expect(mocks.toast).toHaveBeenCalledWith(t("demoMode.note"), "info");

      setMode("saving");
      mocks.confirmSheet.mockImplementationOnce(async () => (setMode("off"), true));
      buttons.get(t("archive.delete"))![0].click();
      await flush();
      expect(mocks.historyDelete).not.toHaveBeenCalled();
      expect(mocks.toast).toHaveBeenCalledWith(t("carSave.importBlocked"), "info");

      setMode("saving");
      mocks.historyReadReport.mockImplementationOnce(async () => (setMode("demo"), {}));
      buttons.get(t("archive.openReport"))![0].click();
      await flush();
      expect(document.querySelector("dialog")).toBeNull();
      expect(mocks.toast).toHaveBeenCalledWith(t("demoMode.note"), "info");
    } finally {
      cleanup();
    }
  });

  it("revalidates inside openReport if mode switches to Demo during pickExport", async () => {
    setMode("off");
    await openHistoryReport({} as Parameters<typeof openHistoryReport>[0], sessionEntry);
    const htmlBtn = buttonsByLabel(document.querySelector("dialog")!).get(t("sessions.reportHtml"))![0];
    mocks.pickExport.mockImplementationOnce(async () => (setMode("demo"), "C:\\Exports\\relatorio.html"));
    htmlBtn.click();
    await flush();
    expect(mocks.saveText).not.toHaveBeenCalled();
    expect(mocks.toast).toHaveBeenCalledWith(t("demoMode.note"), "info");
  });
});

it("forgets only a confirmed deletion, including an outstanding read", async () => {
  const { el, cleanup } = await mountHistory();
  try {
    const buttons = buttonsByLabel(el);
    const open = buttons.get(t("sessions.openCharts"))![0];
    const remove = buttons.get(t("archive.delete"))![0];
    open.click();
    await flush();
    expect(state.viewSession?.archive?.id).toBe(sessionEntry.id);
    mocks.historyDelete.mockRejectedValueOnce(new Error("failed"));
    remove.click();
    await flush();
    expect(state.viewSession?.archive?.id).toBe(sessionEntry.id);
    let finish!: () => void;
    mocks.historyLoadRecording.mockReturnValueOnce(new Promise(resolve => {
      finish = () => resolve({ frames: [{ t_ms: 0, values: {} }] });
    }));
    open.click();
    remove.click();
    await flush();
    expect(state.viewSession).toBeNull();
    finish();
    await flush();
    expect(state.viewSession).toBeNull();
  } finally {
    state.viewSession = null;
    cleanup();
  }
});
