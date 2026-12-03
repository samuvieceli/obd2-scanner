// Connection screen: choose transport, connect, show adapter information.
import { stopPlayback } from "../playback";
import { ask } from "@tauri-apps/plugin-dialog";
import { api, type AdapterInfo, type AdapterReport, type BleDevice, type ConnectionTarget, type ConnectResult, type ElmConfig, type PortInfo } from "../api";
import { t } from "../i18n";
import { emit, invalidateLiveReadings, isDemo, on, resetLiveData, setProblemPanel, state } from "../store";
import { busy, button, clear, errorText, h, infoTip, section, toast, toastAction } from "../ui";
import { addProfileForVin, addProfileWithoutVin, adoptVin, matchVin, prefs, profile, profilesWithoutVin, savePrefs, saveProfile, setActiveProfile } from "../prefs";
import { chooseCar } from "./car-choice";
import { adapterPlace, rememberProtocol, withRememberedProtocol } from "../protocolmemory";
import { isRecord } from "../storage";
import { normalizeVin, vehicleChange } from "../vin";
import { driveInProgress, endDriveForOtherVehicle } from "./drive-summary";
import { active as activeJourney, endJourney } from "../journey-live";
import { loadMaker } from "../maker";
import { currentHistoryVehicle } from "../history";
import { applyLinkProfile, carIdentified, linkChoiceField, linkModeBadge, openLinkTestChoice } from "./link-optimization";

/** The car question already asked on this connection (one per car). */
let askedCar: { connectionId: number; vin: string | null } | null = null;

/** Saving of this connection decided: tells the screens that care (black box, trip). */
function settleCar(choice: typeof state.carSave) {
  if (state.carSave === choice) return;
  state.carSave = choice;
  emit("car-save");
}

function afterCarSettled() {
  emit("history");
  void api.debugHistoryVehicle(currentHistoryVehicle()).catch(() => undefined);
  if (state.carSave !== "saving") return;
  keepProtocol();
  // Right after the car profile is known: offer to optimize its connection.
  carIdentified();
}

/**
 * What tells apart a car that gives no VIN: the engine unit's calibration and
 * name, and the parameters it answers. Null when the unit says nothing about
 * itself (then the person is always asked).
 */
export function carFingerprint(): string | null {
  const identity = state.vehicle?.identity;
  const calibration = identity?.calibration_id?.trim() ?? "";
  const name = identity?.ecu_name?.trim() ?? "";
  if (!calibration && !name) return null;
  const pids = [...(state.adapter?.supported_pids ?? [])].sort((a, b) => a - b).join(",");
  return `${calibration}|${name}|${pids}`;
}

/**
 * Settles the vehicle profile of the connected car. A known VIN picks its
 * profile by itself. A new VIN, or no VIN at all, asks the person which car
 * it is (or to save nothing); until then nothing of this connection is kept.
 */
export function reportVin(value: string | null, { recognize = true } = {}) {
  // The virtual car's VIN must not be learned by (or switch) a real profile.
  if (isDemo()) return;
  const vin = normalizeVin(value);
  const fingerprint = vin ? null : carFingerprint();
  if (!vin && recognize && fingerprint) {
    // A car without VIN recognized by its engine unit: one profile only, or ask.
    const known = profilesWithoutVin().filter((p) => p.fingerprint === fingerprint);
    if (known.length === 1 && !(askedCar?.connectionId === state.connectionId && askedCar.vin === null)) {
      setActiveProfile(known[0].id);
      askedCar = { connectionId: state.connectionId, vin: null };
      settleCar("saving");
      toastAction(t("carSave.recognized", { name: known[0].name }), t("carSave.notThisCar"), () => {
        if (state.connection !== "connected" || normalizeVin(state.vehicle?.identity.vin)) return;
        askedCar = null;
        reportVin(null, { recognize: false });
      });
      afterCarSettled();
      return;
    }
  }
  if (vin) {
    const m = matchVin(vin);
    if (m.kind === "switched") toast(t("profiles.switched", { name: m.profile.name }), "ok");
    if (m.kind !== "unknown") {
      askedCar = { connectionId: state.connectionId, vin };
      settleCar("saving");
      afterCarSettled();
      return;
    }
  }
  const { connectionId } = state;
  if (askedCar?.connectionId === connectionId && askedCar.vin === vin) return;
  askedCar = { connectionId, vin };
  settleCar("pending");
  afterCarSettled();
  void chooseCar(vin).then((choice) => {
    const sameCar = state.connection === "connected" && state.connectionId === connectionId &&
      normalizeVin(state.vehicle?.identity.vin) === vin && !isDemo();
    if (!sameCar) {
      // The car changed while the question was open: ask again for the new one.
      if (askedCar?.connectionId === connectionId && askedCar.vin === vin) askedCar = null;
      return;
    }
    if (choice === "off") {
      settleCar("off");
      toast(t("carSave.offToast"), "info");
    } else if (choice === "new") {
      const created = vin ? addProfileForVin(vin) : addProfileWithoutVin();
      if (fingerprint) saveProfile({ fingerprint }, created.id);
      settleCar("saving");
      toast(t("carSave.created", { name: created.name }), "ok");
    } else if (vin ? adoptVin(choice.profileId, vin) : prefs().profiles.some((p) => p.id === choice.profileId)) {
      if (!vin) {
        setActiveProfile(choice.profileId);
        if (fingerprint) saveProfile({ fingerprint }, choice.profileId);
      }
      settleCar("saving");
      toast(t(vin ? "carSave.adopted" : "profiles.switched", { name: profile().name }), "ok");
    } else {
      // The profile got a VIN or was removed meanwhile: nothing is saved.
      settleCar("off");
      toast(t("carSave.offToast"), "info");
    }
    afterCarSettled();
  }).catch((err) => toast(errorText(err), "error"));
}

/** How long the adapter may wait for the car before the screen suggests turning the ignition on. */
export const IGNITION_HINT_AFTER_MS = 10_000;

/** When the connection in progress reached the car search (the adapter answered). */
let vehicleSearchSince: { connectionId: number; at: number } | null = null;

/** The backend says the adapter answered and the program now looks for the car. */
export function noteConnectStage(connectionId: number, now = Date.now()) {
  if (connectionId !== state.connectionId || state.connection !== "connecting") return;
  vehicleSearchSince = { connectionId, at: now };
}

/**
 * True when the car has been silent long enough to suggest the ignition.
 * The full search (automatic, then protocol by protocol) can take a minute
 * before it gives up, and a car with the ignition off is the usual reason.
 */
export function ignitionHintDue(now = Date.now()): boolean {
  return state.connection === "connecting" && vehicleSearchSince?.connectionId === state.connectionId &&
    now - vehicleSearchSince.at >= IGNITION_HINT_AFTER_MS;
}

/** Why automatic reconnection is off for the current connection (serial port without identity). */
let reconnectOff: ConnectResult["reconnectOff"] = null;

/** The explanation shown on the screen and when the connection drops; empty when it does not apply. */
export function reconnectOffText(): string {
  return reconnectOff ? t(`link.reconnectOff.${reconnectOff}`) : "";
}

/** Same-car question open for this connection (one at a time). */
let askingSameCar: { id: number; revision: number } | null = null;

const currentLink = (id: number, revision: number) =>
  state.connection === "connected" && state.connectionId === id && state.linkRevision === revision;

function finishJourneyForOtherVehicle() {
  return endJourney(true).then((ended) => {
    if (ended && !ended.saved) toast(t("journey.storageFailed"), "error");
  }).catch((error) => toast(errorText(error), "error"));
}

/**
 * A car that gives no VIN after a reconnection cannot be told from another
 * one. The drive, the trip and the recording go on while the person
 * answers; "another car" ends them and leaves the old car's profile.
 */
async function confirmSameVehicle() {
  const prompt = { id: state.connectionId, revision: state.linkRevision };
  if (askingSameCar?.id === prompt.id && askingSameCar.revision === prompt.revision) return;
  askingSameCar = prompt;
  const recording = state.recording.activeId;
  const same = await ask(`${t("profiles.sameCarQuestion")}${recording ? `\n\n${t("profiles.sameCarRecording")}` : ""}`, {
    title: t("profiles.sameCarTitle"),
    okLabel: t("profiles.sameCarYes"),
    cancelLabel: t("profiles.sameCarNo"),
  }).catch((error) => {
    toast(errorText(error), "error");
    return false;
  });
  if (askingSameCar === prompt) askingSameCar = null;
  if (!currentLink(prompt.id, prompt.revision)) return;
  if (same) {
    toast(t("profiles.sameCarKept"), "ok");
    return;
  }
  endDriveForOtherVehicle();
  void finishJourneyForOtherVehicle();
  resetLiveData();
  toast(t("profiles.otherCarConfirmed"), "info");
  emit("connection");
  // Another car that gives no VIN: which profile it is, or save nothing.
  // The old car's identity no longer describes the connected one.
  state.vehicle = null;
  askedCar = null;
  reportVin(null);
  if (recording && state.recording.activeId === recording) {
    const status = await api.stopRecording(recording).catch((error) => {
      toast(errorText(error), "error");
      return undefined;
    });
    if (status && currentLink(prompt.id, prompt.revision) && state.recording.activeId === recording) {
      state.recording = status;
      emit("recording");
    }
  }
}

/**
 * After a reconnection: asks the car for its VIN again before keeping the
 * link to the vehicle profile. A different car ends the running drive, drops
 * the old car's readings and picks (or offers) the profile of the new one. A
 * car that now gives no VIN cannot be told from another one: when there is
 * something to lose (a recording, a drive, a trip or a profile known by VIN),
 * the person is asked whether it is the same car.
 */
export async function recheckVehicle(reconnectedAdapter: AdapterInfo | null) {
  if (isDemo() || state.connection !== "connected") return;
  if (reconnectedAdapter) state.adapter = reconnectedAdapter;
  const attempt = state.connectionId;
  const revision = state.linkRevision;
  const adapter = state.adapter;
  const info = await api.readVehicleInfo().catch(() => undefined);
  if (!currentLink(attempt, revision) || state.adapter !== adapter) return;
  const change = vehicleChange(state.vehicle?.identity.vin, info?.identity.vin);
  if (change === "unknown") {
    // No VIN now: the same car cannot be told from another. Ask instead of
    // ending what is running; the answer does not hold the live readings.
    const hadVin = !!normalizeVin(state.vehicle?.identity.vin);
    if (hadVin || state.recording.recording || driveInProgress() || activeJourney) void confirmSameVehicle();
    return;
  }
  if (change !== "same") {
    endDriveForOtherVehicle();
    void finishJourneyForOtherVehicle();
  }
  if (!info) return;
  if (change === "changed") {
    resetLiveData();
    invalidateLiveReadings();
  }
  state.vehicle = info;
  reportVin(info.identity.vin);
  if (change === "changed") {
    void loadMaker();
    emit("connection");
  }
}

/** Adapter of the current connection, for the remembered protocol (null in the demo). */
let protocolPlace: string | null = null;

/** Keeps the protocol found for this adapter and the car profile now in use. */
function keepProtocol() {
  if (isDemo() || state.carSave !== "saving" || state.vehicleError || !state.adapter) return;
  const p = prefs();
  const memory = rememberProtocol(p.protocolMemory, profile().id, protocolPlace, state.adapter.protocol_number);
  if (memory !== p.protocolMemory) savePrefs({ protocolMemory: memory });
}

/** A new manual link must identify its car before an unfinished trip can resume. */
export async function identifyVehicleAfterConnect() {
  if (!state.identifyingVehicle || state.connection !== "connected" || state.vehicleError || state.link) return;
  const { connectionId, linkRevision, adapter } = state;
  const current = () => state.identifyingVehicle && currentLink(connectionId, linkRevision) && state.adapter === adapter && !state.link;
  const info = await api.readVehicleInfo().catch(() => undefined);
  if (!current()) return;
  const trip = activeJourney;
  const vin = normalizeVin(info?.identity.vin);
  let sameTripCar = false;
  if (trip) {
    const previousVin = normalizeVin(trip.meta.vehicleVin);
    const same = previousVin && vin ? previousVin === vin : await ask(t("profiles.sameCarQuestion"), {
      title: t("profiles.sameCarTitle"),
      okLabel: t("profiles.sameCarYes"),
      cancelLabel: t("profiles.sameCarNo"),
    }).catch((error) => {
      toast(errorText(error), "error");
      return false;
    });
    if (!current()) return;
    if (activeJourney === trip) {
      if (same) {
        trip.meta.vehicleVin = vin ?? previousVin;
        sameTripCar = !vin;
      } else {
        await finishJourneyForOtherVehicle();
        if (!current()) return;
      }
    }
  }
  if (info) {
    state.vehicle = info;
    void loadMaker();
  }
  if (sameTripCar) {
    // No VIN, but the person said it is the car of the running trip.
    askedCar = { connectionId, vin: null };
    settleCar("saving");
    afterCarSettled();
  } else {
    reportVin(info?.identity.vin ?? null);
  }
  state.identifyingVehicle = false;
  emit("connection");
}

/** Clone failures the demo can imitate (see simulator.rs). */
const DEMO_FAULTS = ["hang", "reset", "freeze", "drop", "dtc"] as const;
type Kind = "demo" | "serial" | "tcp" | "ble";

interface Form {
  kind: Kind;
  port: string;
  baud: number;
  host: string;
  tcpPort: number;
  bleId: string;
  bleName: string;
  quirky: boolean;
  config: ElmConfig;
}

const DEFAULT_FORM: Form = {
  kind: "demo",
  port: "",
  baud: 0,
  host: "192.168.0.10",
  tcpPort: 35000,
  bleId: "",
  bleName: "",
  quirky: false,
  config: { command_timeout_ms: 2000, reset_timeout_ms: 5000, search_timeout_ms: 15000, protocol: "0", elm_timeout_hex: "", multi_pid: true },
};

const PROTOCOLS: [string, string][] = [
  ["1", "SAE J1850 PWM (41.6 kbaud)"],
  ["2", "SAE J1850 VPW (10.4 kbaud)"],
  ["3", "ISO 9141-2"],
  ["4", "ISO 14230-4 KWP (5 baud init)"],
  ["5", "ISO 14230-4 KWP (fast init)"],
  ["6", "ISO 15765-4 CAN (11 bit, 500 kbaud)"],
  ["7", "ISO 15765-4 CAN (29 bit, 500 kbaud)"],
  ["8", "ISO 15765-4 CAN (11 bit, 250 kbaud)"],
  ["9", "ISO 15765-4 CAN (29 bit, 250 kbaud)"],
];

/** Keep recognized settings from other versions and recover damaged fields individually. */
export function parseConnectionForm(raw: unknown): Form {
  const form = isRecord(raw) ? raw : {};
  const config = isRecord(form.config) ? form.config : {};
  const defaults = DEFAULT_FORM.config;
  const text = (v: unknown, fallback: string) => typeof v === "string" ? v : fallback;
  const integer = (v: unknown, min: number, max: number, fallback: number) =>
    typeof v === "number" && Number.isInteger(v) && v >= min && v <= max ? v : fallback;
  return {
    kind: form.kind === "serial" || form.kind === "tcp" || form.kind === "ble" ? form.kind : DEFAULT_FORM.kind,
    port: text(form.port, DEFAULT_FORM.port),
    baud: integer(form.baud, 0, 0xffffffff, DEFAULT_FORM.baud),
    host: text(form.host, DEFAULT_FORM.host),
    tcpPort: integer(form.tcpPort, 1, 65535, DEFAULT_FORM.tcpPort),
    bleId: text(form.bleId, DEFAULT_FORM.bleId),
    bleName: text(form.bleName, DEFAULT_FORM.bleName),
    quirky: typeof form.quirky === "boolean" ? form.quirky : DEFAULT_FORM.quirky,
    config: {
      command_timeout_ms: integer(config.command_timeout_ms, 1, 60_000, defaults.command_timeout_ms),
      reset_timeout_ms: integer(config.reset_timeout_ms, 1, 60_000, defaults.reset_timeout_ms),
      search_timeout_ms: integer(config.search_timeout_ms, 1, 60_000, defaults.search_timeout_ms),
      protocol: typeof config.protocol === "string" && /^A?[0-9A-C]$/.test(config.protocol) ? config.protocol : defaults.protocol,
      elm_timeout_hex: typeof config.elm_timeout_hex === "string" && /^[0-9a-f]{2}$/i.test(config.elm_timeout_hex) ? config.elm_timeout_hex : defaults.elm_timeout_hex,
      multi_pid: typeof config.multi_pid === "boolean" ? config.multi_pid : defaults.multi_pid,
    },
  };
}

function loadForm(): Form {
  try {
    const v = localStorage.getItem("connectionForm");
    if (v) return parseConnectionForm(JSON.parse(v));
  } catch {
    /* ignore */
  }
  return structuredClone(DEFAULT_FORM);
}

function saveForm(f: Form) {
  try {
    localStorage.setItem("connectionForm", JSON.stringify(f));
  } catch {
    /* ignore */
  }
}

export function markDisconnected() {
  protocolPlace = null;
  vehicleSearchSince = null;
  reconnectOff = null;
  state.connection = "disconnected";
  state.carSave = "pending";
  askedCar = null;
  state.identifyingVehicle = false;
  state.link = null;
  state.adapter = null;
  state.polling = false;
  state.vehicleError = null;
  state.vehicle = null;
  state.ecus = null;
  setProblemPanel(null);
  invalidateLiveReadings();
  emit("link");
  emit("connection");
}

export async function disconnectCurrent() {
  const previous = state.connectionId;
  const attempt = ++state.connectionId;
  try {
    await api.disconnect();
  } catch (error) {
    if (state.connectionId === attempt) state.connectionId = previous;
    throw error;
  }
  if (state.connectionId === attempt) markDisconnected();
}

export function mount(root: HTMLElement) {
  const form = loadForm();
  let ports: PortInfo[] = [];
  let bleDevices: BleDevice[] = [];
  let scanning = false;
  let showAllBle = false;

  const page = h("div", { class: "page" });
  root.append(page);
  let linkOff: (() => void) | null = null;

  // "Turn the ignition on" while the adapter answers and the car does not.
  // One element, shown by a ticker, so the form is not redrawn each second.
  const ignitionHint = h(
    "div",
    { class: "alert alert-warning", role: "status" },
    h("p", null, t("connection.ignitionHint")),
    h("p", { class: "small muted" }, t("connection.ignitionHintMore")),
  );
  const showIgnitionHint = () => {
    ignitionHint.hidden = !ignitionHintDue();
  };
  const hintTicker = window.setInterval(showIgnitionHint, 1000);

  const render = () => {
    clear(page);
    page.append(h("h1", null, t("connection.title")), h("p", { class: "lead" }, t("connection.intro")));
    if (state.connection === "connected") {
      page.append(connectedCard());
    } else {
      page.append(typePicker(), formCard());
    }
    page.append(firstSteps(), logCard());
  };

  /** Short "first steps" card, until the user hides it. */
  const firstSteps = () => {
    let hidden = false;
    try {
      hidden = localStorage.getItem("firstStepsHidden") === "1";
    } catch {
      /* show it */
    }
    const setHidden = (v: boolean) => {
      try {
        localStorage.setItem("firstStepsHidden", v ? "1" : "0");
      } catch {
        /* only for this session */
      }
      render();
    };
    if (hidden) return h("p", { class: "small" }, h("a", { href: "#/connection", onclick: (e: Event) => (e.preventDefault(), setHidden(false)) }, t("firstSteps.show")));
    const connected = state.connection === "connected";
    const step = (key: string, action: HTMLElement | null) => h("li", null, h("span", null, t(`firstSteps.${key}`)), action ? " " : "", action);
    const link = (href: string, label: string) => h("a", { href, class: "btn btn-ghost btn-sm" }, label);
    return h(
      "section",
      { class: "card first-steps" },
      h("h2", null, t("firstSteps.title")),
      h(
        "ol",
        null,
        step(
          "demo",
          connected || form.kind === "demo"
            ? null
            : button(t("firstSteps.useDemo"), () => {
                form.kind = "demo";
                saveForm(form);
                render();
              }, "ghost", { class: "btn btn-ghost btn-sm" }),
        ),
        step("dashboard", connected ? link("#/dashboard", t("nav.dashboard")) : null),
        step("codes", connected ? link("#/diagnostics", t("nav.diagnostics")) : null),
        step("guided", connected ? link("#/guided", t("nav.guided")) : null),
        step("help", link("#/glossary", t("nav.glossary"))),
      ),
      button(t("firstSteps.hide"), () => setHidden(true), "ghost"),
    );
  };

  const typePicker = () => {
    const kinds: Kind[] = ["demo", "serial", "tcp", "ble"];
    return h(
      "div",
      { class: "type-grid", role: "radiogroup", "aria-label": t("connection.title") },
      kinds.map((k) =>
        h(
          "button",
          {
            type: "button",
            role: "radio",
            "aria-checked": form.kind === k ? "true" : "false",
            class: `type-card ${form.kind === k ? "selected" : ""}`,
            onclick: () => {
              form.kind = k;
              saveForm(form);
              render();
              if (k === "serial") refreshPorts();
              if (k === "ble" && !bleDevices.length) scanBle();
            },
          },
          h("strong", null, t(`connection.types.${k}`)),
          h("span", null, t(`connection.types.${k}Desc`)),
        ),
      ),
    );
  };

  const portSelect = h("select", { id: "port" });
  const fillPorts = () => {
    clear(portSelect);
    for (const p of ports) {
      const kind = t(`connection.portKind.${p.kind}`);
      const label = `${p.name} — ${kind}${p.description ? ` (${p.description})` : ""}`;
      portSelect.append(h("option", { value: p.name, selected: p.name === form.port }, label));
    }
    if (!form.port || !ports.some((p) => p.name === form.port)) form.port = ports[0]?.name ?? "";
  };
  const refreshPorts = async () => {
    try {
      ports = await api.listPorts();
    } catch (e) {
      toast(errorText(e), "error");
      ports = [];
    }
    if (form.kind === "serial") render();
  };

  const scanBle = async () => {
    if (scanning) return;
    scanning = true;
    render();
    try {
      bleDevices = await api.scanBle(5);
    } catch (e) {
      toast(errorText(e), "error");
      bleDevices = [];
    }
    scanning = false;
    if (form.kind === "ble") render();
  };

  const numberField = (label: string, value: number, set: (v: number) => void, min = 100, max = 60000) =>
    h(
      "label",
      { class: "field" },
      h("span", null, label),
      h("input", {
        type: "number",
        min,
        max,
        step: 100,
        value: String(value),
        onchange: (e: Event) => {
          const input = e.target as HTMLInputElement;
          const v = Number(input.value);
          // Empty or invalid: keep the previous value (0 or NaN would break
          // the next connection).
          if (input.value.trim() === "" || !Number.isFinite(v)) {
            input.value = String(value);
            return;
          }
          const ok = Math.min(max, Math.max(min, Math.round(v)));
          input.value = String(ok);
          value = ok;
          set(ok);
          saveForm(form);
        },
      }),
    );

  const formCard = () => {
    const card = h("section", { class: "card" });
    if (form.kind === "demo") {
      card.append(
        h(
          "label",
          { class: "check" },
          h("input", {
            type: "checkbox",
            checked: form.quirky,
            onchange: (e: Event) => {
              form.quirky = (e.target as HTMLInputElement).checked;
              saveForm(form);
            },
          }),
          h("span", null, t("connection.quirky")),
        ),
      );
    } else if (form.kind === "serial") {
      fillPorts();
      portSelect.onchange = () => {
        form.port = portSelect.value;
        saveForm(form);
      };
      const baud = h(
        "select",
        {
          id: "baud",
          onchange: (e: Event) => {
            form.baud = Number((e.target as HTMLSelectElement).value);
            saveForm(form);
          },
        },
        h("option", { value: "0", selected: form.baud === 0 }, t("connection.baudAuto")),
        [38400, 9600, 115200, 57600, 230400, 500000].map((b) =>
          h("option", { value: String(b), selected: form.baud === b }, String(b)),
        ),
      );
      card.append(
        h(
          "div",
          { class: "row" },
          h("label", { class: "field grow", for: "port" }, h("span", null, t("connection.port")), ports.length ? portSelect : h("p", { class: "muted" }, t("connection.noPorts"))),
          button(t("common.refresh"), () => refreshPorts(), "ghost"),
        ),
        h("label", { class: "field", for: "baud" }, h("span", null, t("connection.baud")), baud),
        h("details", { class: "help" }, h("summary", null, t("connection.btHelpTitle")), h("p", null, t("connection.btHelp"))),
      );
    } else if (form.kind === "ble") {
      const shown = showAllBle ? bleDevices : bleDevices.filter((d) => d.likely_obd || d.id === form.bleId);
      const list = h(
        "div",
        { class: "ble-list", role: "radiogroup", "aria-label": t("connection.bleDevices") },
        shown.map((d) =>
          h(
            "label",
            { class: `ble-item ${d.id === form.bleId ? "selected" : ""}` },
            h("input", {
              type: "radio",
              name: "ble",
              checked: d.id === form.bleId,
              onchange: () => {
                form.bleId = d.id;
                form.bleName = d.name;
                saveForm(form);
                render();
              },
            }),
            h("strong", null, d.name || t("connection.bleNoName")),
            h("span", { class: "muted small mono" }, d.id),
            d.rssi !== null ? h("span", { class: "muted small" }, t("connection.bleSignal", { rssi: d.rssi })) : null,
          ),
        ),
      );
      card.append(
        h(
          "div",
          { class: "row" },
          h("p", { class: "grow muted small" }, scanning ? t("connection.bleScanning") : shown.length ? t("connection.bleChoose") : t("connection.bleNone")),
          button(scanning ? t("connection.bleScanning") : t("connection.bleScan"), () => scanBle(), "ghost"),
        ),
        list,
      );
      if (bleDevices.length > shown.length || showAllBle)
        card.append(
          h(
              "label",
              { class: "check" },
              h("input", {
                type: "checkbox",
                checked: showAllBle,
                onchange: (e: Event) => {
                  showAllBle = (e.target as HTMLInputElement).checked;
                  render();
                },
              }),
              h("span", null, t("connection.bleShowAll", { n: bleDevices.length })),
          ),
        );
      card.append(h("details", { class: "help" }, h("summary", null, t("connection.bleHelpTitle")), h("p", null, t("connection.bleHelp"))));
    } else if (form.kind === "tcp") {
      card.append(
        h(
          "div",
          { class: "row" },
          h(
            "label",
            { class: "field grow" },
            h("span", null, t("connection.host")),
            h("input", {
              type: "text",
              value: form.host,
              onchange: (e: Event) => {
                form.host = (e.target as HTMLInputElement).value.trim();
                saveForm(form);
              },
            }),
          ),
          numberField(t("connection.tcpPort"), form.tcpPort, (v) => (form.tcpPort = v), 1, 65535),
        ),
      );
    }

    // Advanced options (timeouts and protocol).
    const proto = h(
      "select",
      {
        onchange: (e: Event) => {
          form.config.protocol = (e.target as HTMLSelectElement).value;
          saveForm(form);
        },
      },
      h("option", { value: "0", selected: form.config.protocol === "0" }, t("connection.protocolAuto")),
      PROTOCOLS.map(([v, label]) => h("option", { value: v, selected: form.config.protocol === v }, `${v} — ${label}`)),
    );
    card.append(
      h(
        "details",
        { class: "advanced" },
        h("summary", null, t("connection.advanced")),
        h("p", { class: "muted small" }, t("connection.advancedHelp")),
        h("label", { class: "field" }, h("span", null, t("connection.protocol")), proto),
        h(
          "label",
          { class: "check" },
          h("input", {
            type: "checkbox",
            checked: form.config.multi_pid,
            onchange: (e: Event) => {
              form.config.multi_pid = (e.target as HTMLInputElement).checked;
              saveForm(form);
            },
          }),
          h("span", null, t("connection.multiPid")),
          infoTip(t("connection.multiPidHelp")),
        ),
        h(
          "div",
          { class: "row" },
          numberField(t("connection.commandTimeout"), form.config.command_timeout_ms, (v) => (form.config.command_timeout_ms = v)),
          numberField(t("connection.resetTimeout"), form.config.reset_timeout_ms, (v) => (form.config.reset_timeout_ms = v)),
          numberField(t("connection.searchTimeout"), form.config.search_timeout_ms, (v) => (form.config.search_timeout_ms = v)),
        ),
      ),
    );

    card.append(
      h(
        "label",
        { class: "check" },
        h("input", {
          type: "checkbox",
          checked: prefs().autoReconnect,
          onchange: (e: Event) => savePrefs({ autoReconnect: (e.target as HTMLInputElement).checked }),
        }),
        h("span", null, t("link.autoReconnect")),
        infoTip(t("link.autoReconnectHelp")),
      ),
    );

    const connectBtn = button(t("common.connect"), doConnect, "primary", { class: "btn btn-primary btn-lg" });
    connectBtn.disabled =
      (form.kind === "serial" && !form.port) || (form.kind === "ble" && (!form.bleId || scanning)) || state.connection === "connecting";
    const actions = h("div", { class: "actions" }, connectBtn);
    if (state.connection === "connecting") {
      connectBtn.textContent = t("status.connecting");
      const cancel = button(t("common.cancel"), async () => {
        await busy(cancel, disconnectCurrent);
      }, "secondary");
      actions.append(cancel);
    }
    if (form.kind === "demo") card.prepend(actions);
    else card.append(actions, ignitionHint);
    showIgnitionHint();
    return card;
  };

  const doConnect = async () => {
    if (state.restoringBackup) {
      toast(t("backup.restoring"), "info");
      return;
    }
    let target: ConnectionTarget;
    if (form.kind === "serial") target = { kind: "serial", port: form.port, baud_rate: form.baud };
    else if (form.kind === "tcp") target = { kind: "tcp", host: form.host, port: form.tcpPort };
    else if (form.kind === "ble") target = { kind: "ble", id: form.bleId, name: form.bleName };
    else target = { kind: "demo" };
    const attempt = ++state.connectionId;
    stopPlayback();
    vehicleSearchSince = null;
    reconnectOff = null;
    state.connection = "connecting";
    state.link = null;
    emit("link");
    emit("connection");
    protocolPlace = adapterPlace(target);
    const config = withRememberedProtocol(form.config, prefs().protocolMemory, profile().id, protocolPlace);
    const res = await api.connect(target, config, form.quirky, prefs().autoReconnect, attempt).catch((error) => {
      if (attempt === state.connectionId) toast(errorText(error), "error");
      return undefined;
    });
    if (attempt !== state.connectionId) return;
    vehicleSearchSince = null;
    if (res) {
      reconnectOff = res.reconnectOff;
      setProblemPanel(null);
      resetLiveData();
      state.demoEngineOff = false;
      state.readingPaused = false;
      state.connection = "connected";
      state.carSave = "pending";
      state.adapter = res.adapter;
      state.linkRevision = res.linkRevision;
      state.vehicleError = res.vehicleError;
      toast(t("connection.connected", { transport: res.adapter.transport }), "ok");
      void applyLinkProfile();
      state.identifyingVehicle = !isDemo();
      if (state.identifyingVehicle) void identifyVehicleAfterConnect();
      else if (!res.vehicleError) void api.readVehicleInfo().then((info) => {
        if (!currentLink(attempt, res.linkRevision) || state.adapter !== res.adapter) return;
        state.vehicle = info;
        void loadMaker();
      }).catch(() => undefined);
    } else {
      markDisconnected();
      return;
    }
    emit("connection");
  };

  const connectedCard = () => {
    const a = state.adapter!;
    const card = section(
      t("connection.connected", { transport: a.transport }),
      h(
        "dl",
        { class: "kv" },
        h("dt", null, t("connection.adapterVersion")),
        h(
          "dd",
          null,
          a.version || t("common.unknown"),
          a.likely_clone ? [" ", h("span", { class: "badge" }, t("connection.clone")), " ", infoTip(t("connection.cloneHelp"))] : null,
        ),
        h("dt", null, t("connection.protocolDetected")),
        h("dd", null, a.protocol || "—"),
        h("dt", null, t("connection.supportedPids"), " ", infoTip(t("dashboard.chooseHelp"))),
        h("dd", null, String(a.supported_pids.length)),
        a.unsupported_at.length ? h("dt", null, t("connection.unsupportedAt"), " ", infoTip(t("connection.unsupportedAtHelp"))) : null,
        a.unsupported_at.length ? h("dd", { class: "mono" }, a.unsupported_at.join(", ")) : null,
      ),
    );
    if (state.vehicleError) {
      const retry = button(t("connection.retryVehicle"), async () => {
        const info = await busy(retry, () => api.retryVehicle());
        if (info && state.connection === "connected" && state.adapter === a) {
          state.adapter = info;
          state.vehicleError = null;
          emit("connection");
          void identifyVehicleAfterConnect();
        }
      }, "primary");
      card.append(
        h("div", { class: "alert alert-warning" }, h("p", null, t(state.polling ? "connection.vehicleWaiting" : "connection.vehicleNoResponse")), h("p", { class: "small muted" }, errorText(state.vehicleError)), h("p", { class: "small" }, t("connection.kLineHint")), retry),
      );
    }
    const offText = reconnectOffText();
    if (offText) card.append(h("p", { class: "small muted", role: "note" }, offText));
    const disc = button(t("common.disconnect"), async () => {
      await busy(disc, disconnectCurrent);
    }, "danger");
    card.append(h("div", { class: "actions" }, h("a", { class: "btn btn-primary", href: "#/dashboard" }, t("nav.dashboard")), disc));
    card.append(linkBox());
    card.append(adapterTestBox());
    if (a.transport.startsWith("Demo")) card.append(demoFaults());
    return card;
  };

  /** Connection profile in use, the choice of profile and "Test my connection". */
  const linkBox = () => {
    const box = h("div", { class: "field" });
    const fill = () => {
      clear(box);
      box.append(
        h("div", { class: "row wrap" }, linkModeBadge(), button(t("linkOpt.test"), openLinkTestChoice, "ghost", { title: t("linkOpt.testHelp") })),
        linkChoiceField(),
      );
    };
    fill();
    // Updated on its own: a redraw of the card would close the open sections.
    linkOff?.();
    linkOff = on("link", fill);
    return box;
  };

  /** Tries AT commands of each ELM327 version to tell the adapter's real level. */
  const adapterTestBox = () => {
    const out = h("div");
    const show = (r: AdapterReport) => {
      clear(out);
      const verdict = !r.real
        ? t("adapterTest.verdictNone")
        : r.overclaims
          ? t("adapterTest.verdictClone", { claimed: r.claimed ?? "?", real: r.real })
          : t("adapterTest.verdictOk", { real: r.real });
      out.append(
        h("div", { class: `alert ${r.overclaims || !r.real ? "alert-warning" : "alert-ok"}` }, h("p", null, verdict), h("p", { class: "small muted" }, t("adapterTest.meaning"))),
        h(
          "div",
          { class: "probe-grid" },
          r.probes.map((p) =>
            h(
              "span",
              { class: `probe probe-${p.result}`, title: t(`adapterTest.result.${p.result}`) },
              h("small", null, `v${p.version}`),
              ` ${p.command} `,
              p.result === "accepted" ? "✓" : p.result === "rejected" ? "✗" : "…",
            ),
          ),
        ),
      );
    };
    const run: HTMLButtonElement = button(t("adapterTest.run"), async () => {
      const r = await busy(run, () => api.testAdapter());
      if (r) show(r);
    }, "secondary");
    return h(
      "details",
      { class: "help" },
      h("summary", null, t("adapterTest.title")),
      h("p", { class: "small muted" }, t("adapterTest.intro")),
      run,
      out,
    );
  };

  /** Demo only: buttons that make the virtual adapter fail like a clone. */
  const demoFaults = () =>
    h(
      "details",
      { class: "help" },
      h("summary", null, t("link.demoTitle")),
      h("p", { class: "small muted" }, t("link.demoIntro")),
      h("p", { class: "small muted" }, t("demoMode.note")),
      h(
        "div",
        { class: "row wrap" },
        DEMO_FAULTS.map((f) => {
          const b: HTMLButtonElement = button(t(`link.demo.${f}`), async () => {
            await busy(b, () => api.sendRaw(`ATSIM${f.toUpperCase()}`, 1000));
            toast(t(`link.demo.${f}Done`), "info");
          }, "ghost", { title: t(`link.demo.${f}Help`) });
          return b;
        }),
        engineToggle(),
      ),
    );

  /** Demo only: stops or starts the virtual engine (clearing codes needs it stopped). */
  const engineToggle = () => {
    const label = () => t(state.demoEngineOff ? "link.demo.engineOn" : "link.demo.engineOff");
    const b: HTMLButtonElement = button(label(), async () => {
      const off = !state.demoEngineOff;
      if ((await busy(b, () => api.sendRaw(off ? "ATSIMOFF" : "ATSIMON", 1000))) === undefined) return;
      state.demoEngineOff = off;
      b.textContent = label();
      toast(t(off ? "link.demo.engineOffDone" : "link.demo.engineOnDone"), "info");
    }, "ghost", { title: t("link.demo.engineHelp") });
    return b;
  };

  const logBox = h("pre", { class: "log", "aria-live": "off" });
  let logRaf = 0;
  const renderLog = () => {
    logRaf = 0;
    if (!(logBox.parentElement as HTMLDetailsElement | null)?.open) return;
    const lines = state.logs.slice(-200).map((l) => {
      const prefix = l.dir === "tx" ? "→ " : l.dir === "rx" ? "← " : "· ";
      return prefix + l.text.replace(/\n/g, " | ");
    });
    logBox.textContent = lines.join("\n");
    logBox.scrollTop = logBox.scrollHeight;
  };
  const scheduleLog = () => {
    if (!logRaf && (logBox.parentElement as HTMLDetailsElement | null)?.open) logRaf = requestAnimationFrame(renderLog);
  };
  const logCard = () => h("details", { class: "card log-card", ontoggle: scheduleLog }, h("summary", null, t("connection.log")), logBox);

  // Redraw only when the connection really changes: reading on/off and link
  // banners also announce "connection", and a redraw would close the open
  // sections (adapter test, demo faults, log) under the user's mouse.
  const shownFor = () => `${state.connection}|${state.adapter?.transport ?? ""}|${state.adapter?.supported_pids.length ?? 0}|${!!state.vehicleError}|${state.polling}`;
  let shown = shownFor();
  const onConnection = () => {
    if (shownFor() === shown) return;
    shown = shownFor();
    render();
  };
  render();
  if (form.kind === "serial") refreshPorts();
  const offs = [on("connection", onConnection), on("log", scheduleLog)];
  return () => {
    window.clearInterval(hintTicker);
    cancelAnimationFrame(logRaf);
    linkOff?.();
    offs.forEach((f) => f());
  };
}
