// @vitest-environment happy-dom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { getLang, setLang, t } from "./i18n";
import { newProfile, prefs, savePrefs } from "./prefs";
import { setTestActive, state } from "./store";

const mocks = vi.hoisted(() => ({
  pickRecording: vi.fn(),
  openExternalRecordingReport: vi.fn(),
  clearDtcs: vi.fn(),
  readDtcs: vi.fn(),
  historyList: vi.fn(),
  historyRenameProfile: vi.fn(),
  linkProfiles: vi.fn(),
  linkTestHistory: vi.fn(),
  linkImportProfiles: vi.fn(),
  recordingStatus: vi.fn(),
  debugStatus: vi.fn(),
  getPrivacy: vi.fn(),
  setPrivacy: vi.fn(),
}));

vi.mock("./api", () => ({
  isTauri: () => false,
  api: {
    clearDtcs: mocks.clearDtcs,
    readDtcs: mocks.readDtcs,
    historyList: mocks.historyList,
    historyRenameProfile: mocks.historyRenameProfile,
    linkProfiles: mocks.linkProfiles,
    linkTestHistory: mocks.linkTestHistory,
    linkImportProfiles: mocks.linkImportProfiles,
    recordingStatus: mocks.recordingStatus,
    debugStatus: mocks.debugStatus,
    getPrivacy: mocks.getPrivacy,
    setPrivacy: mocks.setPrivacy,
  },
}));
vi.mock("./file-dialog", () => ({ pickRecording: mocks.pickRecording, pickExport: vi.fn() }));
vi.mock("./history", () => ({ openExternalRecordingReport: mocks.openExternalRecordingReport }));
vi.mock("./views/history", () => ({ historySection: () => document.createElement("section") }));
vi.mock("./views/dashboard", () => ({ toggleRecording: vi.fn() }));
vi.mock("@tauri-apps/plugin-opener", () => ({ openUrl: vi.fn(), revealItemInDir: vi.fn() }));

import { h, openModal, toast } from "./ui";
import { changeLanguage, languageLocked } from "./units";
import { mount as mountSettings } from "./views/settings";
import { mount as mountSessions } from "./views/sessions";
import { mount as mountDiagnostics } from "./views/diagnostics";
import { linkSettingsSection } from "./views/link-optimization";

const realAdapter = {
  transport: "Serial COM3", version: "ELM327 v1.5", protocol: "ISO 15765-4 CAN",
  protocol_number: "6", battery_v: 12.6, supported_pids: [], unsupported_at: [], likely_clone: false,
} as NonNullable<typeof state.adapter>;
const flush = async () => { await Promise.resolve(); await Promise.resolve(); await new Promise((r) => setTimeout(r, 0)); };

beforeEach(() => {
  vi.resetAllMocks();
  localStorage.clear();
  setLang("pt-BR");
  document.body.innerHTML = "";
  state.connection = "disconnected";
  state.connectionId = 1;
  state.linkRevision = 1;
  state.vehicleEpoch = 1;
  state.adapter = null;
  state.carSave = "saving";
  state.playback = null;
  state.link = null;
  state.deletingProfile = false;
  state.recording.recording = false;
  state.recording.frames = 0;
  state.recording.full = false;
  setTestActive("performance", false);
  mocks.historyList.mockResolvedValue([]);
  mocks.linkProfiles.mockResolvedValue([]);
  mocks.linkTestHistory.mockResolvedValue([]);
  mocks.debugStatus.mockResolvedValue({ active: false, files: 0, bytes: 0, auto_off_at: null, dir: "" });
  mocks.getPrivacy.mockResolvedValue({ effective: "private", persisted: "private", pending: false, diaryConfirmed: true });
  mocks.setPrivacy.mockResolvedValue(undefined);
});

afterEach(() => {
  state.connection = "disconnected";
  state.adapter = null;
  state.carSave = "saving";
  setTestActive("performance", false);
  state.recording.recording = false;
  document.body.innerHTML = "";
});

describe("coerência de idioma, avisos em modais, formulários e travas assíncronas (2B1-B)", () => {
  it("bloqueia troca de idioma em Demo, não salvar, teste ativo ou gravação", () => {
    expect(languageLocked()).toBe(false);
    expect(changeLanguage("en-US")).toBe(true);
    expect(getLang()).toBe("en-US");

    state.connection = "connected";
    state.adapter = realAdapter;
    state.carSave = "off";
    expect(languageLocked()).toBe(true);
    expect(changeLanguage("en-GB")).toBe(false);
    expect(getLang()).toBe("en-US");

    state.carSave = "saving";
    setTestActive("performance", true);
    expect(languageLocked()).toBe(true);
    expect(changeLanguage("pt-BR")).toBe(false);

    setTestActive("performance", false);
    state.recording.recording = true;
    expect(languageLocked()).toBe(true);
    expect(changeLanguage("pt-BR")).toBe(false);
  });

  it("reancora avisos ao fechar modais aninhados e diálogos manuais", () => {
    const outer = openModal([h("p", null, "outer")]);
    const inner = openModal([h("p", null, "inner")]);
    toast("aviso persistente");
    expect(inner.dialog.querySelector(".toasts")?.textContent).toContain("aviso persistente");
    inner.close();
    expect(outer.dialog.querySelector(".toasts")?.textContent).toContain("aviso persistente");
    outer.close();
    expect(document.body.querySelector(":scope > .toasts")?.textContent).toContain("aviso persistente");

    const manual = h("dialog", { open: true }, "manual") as HTMLDialogElement;
    document.body.append(manual);
    toast("aviso manual");
    expect(manual.querySelector(".toasts")?.textContent).toContain("aviso manual");
    manual.open = false;
    manual.dispatchEvent(new Event("close"));
    expect(document.body.querySelector(":scope > .toasts")?.textContent).toContain("aviso manual");
  });

  it("desabilita e reverte o nome do perfil em Ajustes quando gravação do carro está desligada", () => {
    const car = { ...newProfile("Carro A"), id: "car-a" };
    savePrefs({ profiles: [prefs().profiles[0], car], activeProfile: "car-a" });
    state.connection = "connected";
    state.adapter = realAdapter;
    state.carSave = "off";

    const root = h("div");
    document.body.append(root);
    const unmount = mountSettings(root);
    const input = root.querySelector<HTMLInputElement>('input[maxlength="40"]')!;
    expect(input.disabled).toBe(true);
    input.value = "Outro Nome";
    input.dispatchEvent(new Event("change"));
    expect(input.value).toBe("Carro A");
    expect(prefs().profiles.find((p) => p.id === "car-a")?.name).toBe("Carro A");
    unmount();
  });

  it("trava o botão de relatório de arquivo já durante o seletor", async () => {
    let resolvePick!: (v: string | null) => void;
    mocks.pickRecording.mockReturnValue(new Promise<string | null>((r) => { resolvePick = r; }));
    const root = h("div");
    document.body.append(root);
    const unmount = mountSessions(root);
    const btn = [...root.querySelectorAll("button")].find((b) => b.textContent === t("sessions.reportFile"))!;
    btn.click();
    btn.click();
    expect(btn.disabled).toBe(true);
    expect(mocks.pickRecording).toHaveBeenCalledTimes(1);
    resolvePick(null);
    await flush();
    expect(btn.disabled).toBe(false);
    unmount();
  });

  it("mantém o botão de limpar falhas ocupado durante a releitura pós-limpeza", async () => {
    state.connection = "connected";
    state.adapter = realAdapter;
    state.dtcs = { stored: [{ code: "P0300", description: "Falha", system: "Motor", generic: true, known: true, brand: null, translated: true }], pending: [], permanent: [] };
    mocks.clearDtcs.mockResolvedValue(undefined);
    let resolveRead!: (v: typeof state.dtcs) => void;
    mocks.readDtcs.mockReturnValue(new Promise((r) => { resolveRead = r; }));

    const root = h("div");
    document.body.append(root);
    const unmount = mountDiagnostics(root);
    const clearBtn = [...root.querySelectorAll("button")].find((b) => b.textContent === t("dtc.clearCodes"))!;
    clearBtn.click();
    await flush();
    const okBtn = [...document.querySelectorAll<HTMLButtonElement>("dialog button")].find((b) => b.textContent === t("dtc.clearCodes"))!;
    okBtn.click();
    await flush();
    expect(clearBtn.disabled).toBe(true);
    resolveRead({ stored: [], pending: [], permanent: [] });
    await flush();
    expect(clearBtn.disabled).toBe(false);
    unmount?.();
  });

  it("remove o input oculto de arquivo ao cancelar importação de perfis de enlace", async () => {
    const offs: (() => void)[] = [];
    const sec = linkSettingsSection(offs);
    document.body.append(sec);
    await flush();
    const importBtn = [...sec.querySelectorAll("button")].find((b) => b.textContent === t("linkOpt.file.import"))!;
    importBtn.click();
    const input = document.body.querySelector<HTMLInputElement>('input[type="file"]');
    expect(input).not.toBeNull();
    input!.dispatchEvent(new Event("cancel"));
    await flush();
    expect(document.body.querySelector('input[type="file"]')).toBeNull();
    offs.forEach((f) => f());
  });
});
