// Connection screen: choose transport, connect, show adapter information.
import { stopPlayback } from "../playback";
import { api, type AdapterInfo, type AdapterReport, type BleDevice, type ConnectionTarget, type ConnectResult, type PortInfo, type VehicleInfo } from "../api";
import { t } from "../i18n";
import { emit, invalidateLiveReadings, isDemo, notSaving, on, resetLiveData, setProblemPanel, state } from "../store";
import { busy, button, clear, confirmSheet, errorParts, errorText, h, infoTip, section, toast } from "../ui";
import { addProfileForVin, addProfileWithoutVin, adoptVin, matchVin, prefs, profile, profilesWithoutVin, savePrefs, saveProfile, setActiveProfile, STANDARD_PROFILE } from "../prefs";
import { chooseCar } from "./car-choice";
import { adapterPlace, rememberProtocol, withRememberedProtocol } from "../protocolmemory";
import { readText, writeText } from "../storage";
import { normalizeVin } from "../vin";
import { driveInProgress, endDriveForOtherVehicle } from "./drive-summary";
import { active as activeJourney, endJourney } from "../journey-live";
import { loadMaker } from "../maker";
import { currentHistoryVehicle } from "../history";
import { applyLinkProfile, carIdentified, linkChoiceField, linkModeBadge, openLinkTestChoice } from "./link-optimization";
import { connectionChoice } from "./connection-choices";
import { DEMO_FAULTS, loadForm, PROTOCOLS, saveForm, type Form, type Kind } from "./connection-form";
import { safetyPending } from "../safety";
import { exampleButton } from "./example";
import { checkView, quickCheckResult, quickCheckRunning, startQuickCheck } from "./quick-check";

export { parseConnectionForm } from "./connection-form";

/** The car question and its answer belong to one physical link and VIN. */
let askedCar: { connectionId: number; linkRevision: number; vin: string | null; cancel: AbortController } | null = null;

function clearCarQuestion() {
  const previous = askedCar;
  askedCar = null;
  previous?.cancel.abort();
}

/** Saving of this connection decided: tells the screens that care (trip). */
function settleCar(choice: typeof state.carSave) {
  if (state.carSave === choice) return;
  state.carSave = choice;
  emit("car-save");
}

let debugOwnerUpdate = Promise.resolve();
let recordingGateUpdate = Promise.resolve();

function setRecordingSuspended(connectionId: number, linkRevision: number, suspended: boolean) {
  const update = recordingGateUpdate.then(() => api.setRecordingSuspended(connectionId, linkRevision, suspended));
  recordingGateUpdate = update.catch(() => undefined);
  return update;
}

function afterCarSettled() {
  emit("history");
  const { connectionId, linkRevision } = state;
  debugOwnerUpdate = debugOwnerUpdate.then(async () => {
    if (currentLink(connectionId, linkRevision)) {
      await api.debugHistoryVehicle({ ...currentHistoryVehicle(), demo: notSaving() }, connectionId, linkRevision);
    }
  }).catch(() => undefined);
  // An unconfirmed or refused car uses the standard mode.
  void applyLinkProfile();
  if (state.carSave !== "saving") return;
  if (!state.recheckingVehicle) {
    void setRecordingSuspended(connectionId, linkRevision, false).catch(() => undefined);
  }
  keepProtocol();
  // Right after the car profile is known: offer to optimize its connection.
  carIdentified();
}

/** Central information that helps suggest a car when it gives no VIN. */
export function carFingerprint(): string | null {
  const identity = state.vehicle?.identity;
  const calibration = identity?.calibration_id?.trim() ?? "";
  const name = identity?.ecu_name?.trim() ?? "";
  if (!calibration && !name) return null;
  const pids = [...(state.adapter?.supported_pids ?? [])].sort((a, b) => a - b).join(",");
  return `${calibration}|${name}|${pids}`;
}

function suggestedProfileName(): string | undefined {
  const info = state.vehicle?.vinInfo;
  if (!info) return undefined;
  const make = info.manufacturer?.replace(/\s*\([^)]*\)\s*/g, " ").trim();
  const parts = [make, info.model_year ? String(info.model_year) : ""].filter(Boolean);
  return parts.length ? parts.join(" ").slice(0, 40) : undefined;
}

/** Known VINs select their profile. All other identities require confirmation. */
export function reportVin(value: string | null) {
  if (isDemo() || state.connection !== "connected") return;
  const vin = normalizeVin(value);
  const { connectionId, linkRevision } = state;
  if (askedCar?.connectionId === connectionId && askedCar.linkRevision === linkRevision && askedCar.vin === vin) return;
  clearCarQuestion();
  const question = { connectionId, linkRevision, vin, cancel: new AbortController() };
  askedCar = question;
  if (vin) {
    const m = matchVin(vin);
    if (m.kind === "switched") toast(t("profiles.switched", { name: m.profile.name }), "ok");
    if (m.kind !== "unknown") {
      settleCar("saving");
      afterCarSettled();
      return;
    }
  }
  const fingerprint = vin ? null : carFingerprint();
  const matching = fingerprint ? profilesWithoutVin().filter((p) => p.fingerprint === fingerprint) : [];
  const suggestedId = matching.length === 1 ? matching[0].id : undefined;
  settleCar("pending");
  afterCarSettled();
  const suggestedName = suggestedProfileName();
  const askPromise = suggestedName
    ? chooseCar(vin, suggestedId, question.cancel.signal, suggestedName)
    : chooseCar(vin, suggestedId, question.cancel.signal);
  void askPromise.then((choice) => {
    if (askedCar !== question || !currentLink(connectionId, linkRevision) || isDemo() ||
      normalizeVin(state.vehicle?.identity.vin) !== vin) return;
    if (choice === "off") {
      settleCar("off");
      toast(t("carSave.offToast"), "info");
    } else if (choice === "new" || "newName" in choice) {
      const name = typeof choice === "object" ? choice.newName : undefined;
      const created = vin ? addProfileForVin(vin, name) : addProfileWithoutVin(name);
      if (fingerprint) saveProfile({ fingerprint }, created.id);
      settleCar("saving");
      toast(t("carSave.created", { name: created.name }), "ok");
    } else if (vin ? adoptVin(choice.profileId, vin) : prefs().profiles.some((p) => p.id === choice.profileId && p.id !== STANDARD_PROFILE)) {
      if (!vin) {
        setActiveProfile(choice.profileId);
        if (fingerprint && !normalizeVin(profile().vin)) saveProfile({ fingerprint }, choice.profileId);
      }
      settleCar("saving");
      toast(t(vin ? "carSave.adopted" : "profiles.switched", { name: profile().name }), "ok");
    } else {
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
/** Current user-facing connection stage and last connect error. */
let connectStage: "adapter" | "vehicle" | null = null;
let initialConnection: number | null = null;
let initialRead = 0;
export const awaitingIdentification = () => initialConnection === state.connectionId || state.identifyingVehicle;
let lastConnectError: { text: string; detail: string } | null = null;
/** The Connection screen is open: it shows the error itself, so no message on top. */
let screenOpen = false;

/** The backend says the adapter answered and the program now looks for the car. */
export function noteConnectStage(connectionId: number, now = Date.now()) {
  if (connectionId !== state.connectionId || state.connection !== "connecting") return;
  vehicleSearchSince = { connectionId, at: now };
  connectStage = "vehicle";
  emit("connection");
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

const currentLink = (id: number, revision: number) =>
  state.connection === "connected" && state.connectionId === id && state.linkRevision === revision;

let identityCheck: { id: number; connectionId: number; previousSave: typeof state.carSave; cancel: AbortController } | null = null;
let nextIdentityCheck = 0;

/** Suspend the window's data producers as soon as the worker loses contact. */
export function suspendCarForLinkChange() {
  if (isDemo()) return;
  if (awaitingIdentification()) {
    initialConnection = state.connectionId;
    initialRead++;
    state.identifyingVehicle = false;
    return;
  }
  const previousSave = identityCheck?.connectionId === state.connectionId ? identityCheck.previousSave : state.carSave;
  identityCheck?.cancel.abort();
  identityCheck = { id: ++nextIdentityCheck, connectionId: state.connectionId, previousSave, cancel: new AbortController() };
  clearCarQuestion();
  state.recheckingVehicle = false;
  settleCar("pending");
}

function finishJourneyForOtherVehicle() {
  return endJourney(true).then((ended) => {
    if (ended && !ended.saved) toast(t("journey.storageFailed"), "error");
  }).catch((error) => toast(errorText(error), "error"));
}

function confirmVehicle(question: string, recording: string | null) {
  return confirmSheet(`${question}${recording ? `\n\n${t("profiles.sameCarRecording")}` : ""}`, {
    title: t("profiles.sameCarTitle"),
    okLabel: t("profiles.sameCarYes"),
    cancelLabel: t("profiles.sameCarNo"),
  }).catch((error) => {
    toast(errorText(error), "error");
    return false;
  });
}

/** Revalidates identity on reconnect and when the driver reads it again. */
export async function recheckVehicle(reconnectedAdapter: AdapterInfo | null, manual = false): Promise<VehicleInfo | undefined> {
  if (state.connection !== "connected" || (manual && state.identifyingVehicle)) return;
  if (reconnectedAdapter) state.adapter = reconnectedAdapter;
  if (manual && awaitingIdentification() && !isDemo()) return identifyVehicleAfterConnect();
  const { connectionId, linkRevision, adapter } = state;
  if (isDemo()) {
    const info = await api.readVehicleInfo();
    if (!currentLink(connectionId, linkRevision) || state.adapter !== adapter) return;
    state.vehicle = info;
    void loadMaker();
    return info;
  }

  const previousSave = identityCheck?.connectionId === connectionId ? identityCheck.previousSave : state.carSave;
  const previousVin = normalizeVin(state.vehicle?.identity.vin) ??
    (previousSave === "saving" ? normalizeVin(profile().vin) : null);
  const recording = state.recording.activeId;
  const check = { id: ++nextIdentityCheck, connectionId, previousSave, cancel: new AbortController() };
  identityCheck?.cancel.abort();
  identityCheck = check;
  const current = () =>
    identityCheck === check && !check.cancel.signal.aborted && currentLink(connectionId, linkRevision) && state.adapter === adapter;
  clearCarQuestion();
  state.recheckingVehicle = true;
  settleCar("pending");
  emit("connection");

  try {
    if (manual) {
      await setRecordingSuspended(connectionId, linkRevision, true);
      if (current()) await applyLinkProfile();
    }
    if (!current()) return;
    const info = await api.readVehicleInfo();
    if (!current()) return;
    const vin = normalizeVin(info.identity.vin);
    const sameVin = vin !== null && vin === previousVin;
    let keep = sameVin && previousSave !== "pending";
    if (!vin && previousSave === "saving") {
      keep = await confirmVehicle(t("profiles.sameCarQuestion"), recording);
      if (!current()) return;
    }
    const keepOff = manual && previousSave === "off";
    if (!keep && !keepOff && (recording || driveInProgress() || activeJourney || previousSave === "saving")) {
      endDriveForOtherVehicle();
      if (recording && state.recording.activeId === recording) {
        const status = await api.stopRecording(recording);
        if (!current()) return;
        if (state.recording.activeId === recording) {
          state.recording = status;
          emit("recording");
        }
      }
      await finishJourneyForOtherVehicle();
      if (!current()) return;
    }
    const vinChanged = !keepOff && !keep && !!vin && !!previousVin && previousVin !== vin;
    const acceptVin = !vinChanged ||
      await confirmSheet(t("carSave.changedVinQuestion", { previous: previousVin, vin }), {
        title: t("carSave.title"), okLabel: t("carSave.yes"), cancelLabel: t("carSave.no"),
      }).catch(() => false);
    if (!current()) return;

    if (!keep) resetLiveData();
    state.vehicle = info;
    void loadMaker();
    identityCheck = null;
    state.recheckingVehicle = false;
    if (keep || keepOff || !acceptVin) {
      const choice = keep ? previousSave : "off";
      askedCar = { connectionId, linkRevision, vin, cancel: new AbortController() };
      settleCar(choice);
      afterCarSettled();
      if (keep && !sameVin && choice === "saving") toast(t("profiles.sameCarKept"), "ok");
    } else {
      reportVin(vin);
    }
    return info;
  } catch (error) {
    if (current()) {
      settleCar("off");
      afterCarSettled();
      toast(errorText(error), "error");
    }
  } finally {
    if (identityCheck === check) {
      identityCheck = null;
      state.recheckingVehicle = false;
      emit("connection");
    }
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
export async function identifyVehicleAfterConnect(): Promise<VehicleInfo | undefined> {
  if (!awaitingIdentification() || state.connection !== "connected" || state.vehicleError || state.link || isDemo()) return;
  const { connectionId, linkRevision, adapter } = state;
  const read = ++initialRead;
  initialConnection = connectionId;
  state.identifyingVehicle = true;
  emit("connection");
  const current = () => read === initialRead && currentLink(connectionId, linkRevision) && state.adapter === adapter && !state.link;
  try {
    const info = await api.readVehicleInfo();
    if (!current() || !info?.identity) return;
    await acceptInitialVehicle(info, current, connectionId, linkRevision);
    if (!current()) return;
    initialConnection = null;
    return info;
  } catch (error) {
    if (current()) toast(errorText(error), "error");
  } finally {
    if (current()) {
      state.identifyingVehicle = false;
      emit("connection");
    }
  }
}

async function acceptInitialVehicle(info: VehicleInfo, current: () => boolean, connectionId: number, linkRevision: number) {
  const trip = activeJourney;
  const vin = normalizeVin(info?.identity.vin);
  let sameTripCar = false;
  if (trip) {
    const previousVin = normalizeVin(trip.meta.vehicleVin);
    const same = previousVin && vin ? previousVin === vin : await confirmSheet(t("profiles.sameCarQuestion"), {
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
  state.vehicle = info;
  void loadMaker();
  if (sameTripCar) {
    // No VIN, but the person said it is the car of the running trip.
    if (trip) setActiveProfile(trip.meta.profileId);
    askedCar = { connectionId, linkRevision, vin: null, cancel: new AbortController() };
    settleCar("saving");
    afterCarSettled();
  } else {
    reportVin(info?.identity.vin ?? null);
  }
}

export function markDisconnected() {
  initialConnection = null;
  initialRead++;
  if (isDemo()) resetLiveData();
  protocolPlace = null;
  vehicleSearchSince = null;
  connectStage = null;
  reconnectOff = null;
  state.connection = "disconnected";
  state.carSave = "pending";
  clearCarQuestion();
  identityCheck?.cancel.abort();
  identityCheck = null;
  state.identifyingVehicle = false;
  state.recheckingVehicle = false;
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
  const saving = state.recording.recording && state.recording.frames > 0 && !notSaving();
  const attempt = ++state.connectionId;
  try {
    await api.disconnect();
  } catch (error) {
    if (state.connectionId === attempt) {
      state.connectionId = previous;
      // A reply may have arrived while this connection was being cancelled.
      if (state.identifyingVehicle) {
        initialRead++;
        initialConnection = previous;
        state.identifyingVehicle = false;
        emit("connection");
      }
    }
    throw error;
  }
  if (state.connectionId === attempt) markDisconnected();
  if (saving) toast(t("connection.recordingSaved"), "ok");
}

/** Adapter of the last connection that worked: the only one the program connects to by itself. */
const LAST_CONNECTED = "lastConnected";

/** What the form points to; null while something is missing. */
function targetOf(form: Form): ConnectionTarget | null {
  switch (form.kind) {
    case "serial":
      return { kind: "serial", port: form.port, baud_rate: form.baud };
    case "tcp": {
      const host = form.host.trim();
      return host ? { kind: "tcp", host, port: form.tcpPort } : null;
    }
    case "ble":
      return { kind: "ble", id: form.bleId, name: form.bleName };
    default:
      return { kind: "demo" };
  }
}

async function connectWith(form: Form) {
  if (state.deletingProfile) {
    toast(t("carSave.profileDeleting"), "info");
    return;
  }
  const target = targetOf(form);
  if (!target) return;
  const attempt = ++state.connectionId;
  stopPlayback();
  vehicleSearchSince = null;
  connectStage = "adapter";
  lastConnectError = null;
  reconnectOff = null;
  state.connection = "connecting";
  state.link = null;
  emit("link");
  emit("connection");
  protocolPlace = adapterPlace(target);
  const config = withRememberedProtocol(form.config, prefs().protocolMemory, profile().id, protocolPlace);
  const res = await api.connect(target, config, form.quirky, prefs().autoReconnect, attempt).catch((error) => {
    if (attempt === state.connectionId) {
      lastConnectError = errorParts(error);
      if (!screenOpen) toast(lastConnectError.text, "error");
    }
    return undefined;
  });
  if (attempt !== state.connectionId) return;
  vehicleSearchSince = null;
  if (res) {
    connectStage = null;
    lastConnectError = null;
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
    // The status pill already says "connected"; a real car also gets the profile notice, so one toast is enough there.
    if (isDemo()) toast(t("connection.connected", { transport: res.adapter.transport }), "ok");
    const place = adapterPlace(target);
    if (place) writeText(LAST_CONNECTED, place); // if it fails, only the automatic start is lost
    void applyLinkProfile();
    initialConnection = isDemo() ? null : attempt;
    if (!isDemo()) void identifyVehicleAfterConnect();
    else if (!res.vehicleError) void api.readVehicleInfo().then((info) => {
      if (!currentLink(attempt, res.linkRevision) || state.adapter !== res.adapter) return;
      state.vehicle = info;
      void loadMaker();
    }).catch(() => undefined);
  } else {
    connectStage = null;
    markDisconnected();
    return;
  }
  emit("connection");
}

/**
 * "Connect when the program opens" (off until the person turns it on): one try,
 * only with the saved adapter and only if it already worked. Never the demo.
 */
export function connectOnStart() {
  if (!prefs().autoConnect || safetyPending() || state.connection !== "disconnected" || state.playback) return;
  const form = loadForm();
  const target = targetOf(form);
  const place = target && adapterPlace(target);
  if (!place || readText(LAST_CONNECTED) !== place) return;
  void connectWith(form);
}

export function mount(root: HTMLElement) {
  const form = loadForm();
  let ports: PortInfo[] = [];
  let bleDevices: BleDevice[] = [];
  let scanning = false;
  let disposed = false;
  let portRequest = 0;
  let bleRequest = 0;
  let demoFirstStepsHidden: boolean | undefined;
  let showAllBle = false;

  const page = h("div", { class: "page" });
  root.append(page);
  let linkOff: (() => void) | null = null;
  let quickOff: (() => void) | null = null;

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
  const rateEl = h("dd");
  const showRate = () => {
    rateEl.textContent = state.polling && state.samplesPerSecond > 0 ? t("status.rate", { rate: state.samplesPerSecond }) : "—";
  };
  showRate();
  const hintTicker = window.setInterval(() => {
    showIgnitionHint();
    showRate();
  }, 1000);

  const protocolStage = h("strong");
  const identification = h("div", { role: "status" });
  const reading = h("strong", null, t("connection.stages.identify"));
  const retryIdentity = h("div", { class: "alert alert-warning" },
    h("span", null, t("connection.identityFailed")),
    button(t("connection.retryVehicle"), () => void identifyVehicleAfterConnect(), "primary"),
  );
  const updateStage = () => {
    protocolStage.textContent = t(`connection.stages.${connectStage ?? "adapter"}`);
    const visible = state.connection === "connected" && !isDemo() && !state.link && !state.vehicleError && awaitingIdentification();
    const child = visible ? (state.identifyingVehicle ? reading : retryIdentity) : null;
    if (child !== identification.firstChild) identification.replaceChildren(...(child ? [child] : []));
    identification.hidden = !visible;
  };
  let vehicleErrorMsg: HTMLElement | null = null;
  let connectBtn: HTMLButtonElement | null = null;
  const mainBox = h("div");
  const stepsBox = h("div");
  const logCardEl = () => logCard();
  const kinds: Kind[] = ["demo", "serial", "tcp", "ble"];
  const kindButtons = new Map<Kind, HTMLButtonElement>();
  const syncKindButtons = () => {
    for (const [k, btn] of kindButtons) {
      const selected = form.kind === k;
      btn.setAttribute("aria-checked", selected ? "true" : "false");
      btn.tabIndex = selected ? 0 : -1;
      btn.className = `type-card ${selected ? "selected" : ""}`;
    }
  };
  const selectKind = (k: Kind) => {
    if (k !== form.kind) {
      portRequest++;
      bleRequest++;
      scanning = false;
    }
    form.kind = k;
    saveForm(form);
    syncKindButtons();
    renderFormArea();
    renderSteps();
    if (k === "serial") refreshPorts();
    if (k === "ble" && !bleDevices.length) scanBle();
  };
  const pickerEl = h(
    "div",
    {
      class: "type-grid",
      role: "radiogroup",
      "aria-label": t("connection.title"),
      onkeydown: (e: KeyboardEvent) => {
        const idx = kinds.indexOf(form.kind);
        let nextIdx = -1;
        if (e.key === "ArrowRight" || e.key === "ArrowDown") nextIdx = (idx + 1) % kinds.length;
        else if (e.key === "ArrowLeft" || e.key === "ArrowUp") nextIdx = (idx - 1 + kinds.length) % kinds.length;
        else if (e.key === "Home") nextIdx = 0;
        else if (e.key === "End") nextIdx = kinds.length - 1;
        if (nextIdx < 0) return;
        e.preventDefault();
        const nextKind = kinds[nextIdx];
        selectKind(nextKind);
        kindButtons.get(nextKind)?.focus();
      },
    },
    kinds.map((k) => {
      const btn = h(
        "button",
        {
          type: "button",
          role: "radio",
          onclick: () => selectKind(k),
        },
        h("strong", null, t(`connection.types.${k}`)),
        h("span", null, t(`connection.types.${k}Desc`)),
      );
      kindButtons.set(k, btn);
      return btn;
    }),
  );

  const renderFormArea = () => {
    updateStage();
    clear(mainBox);
    vehicleErrorMsg = null;
    connectBtn = null;
    if (state.connection === "connected") {
      mainBox.append(connectedCard());
    } else {
      syncKindButtons();
      mainBox.append(pickerEl, formCard());
    }
  };

  const renderSteps = () => {
    clear(stepsBox);
    stepsBox.append(firstSteps());
  };

  const titleEl = h("h1");
  const leadEl = h("p", { class: "lead" });
  /** Connected, the screen is about the car, not about choosing an adapter. */
  const renderHead = () => {
    const connected = state.connection === "connected";
    const make = state.vehicle?.vinInfo?.manufacturer;
    titleEl.textContent = !connected ? t("connection.title")
      : isDemo() ? t("connection.demoCar")
      : state.carSave === "saving" ? profile().name
      : make ? [make, state.vehicle?.vinInfo?.model_year].filter(Boolean).join(" ") : t("connection.connectedCar");
    leadEl.textContent = t(!connected ? "connection.intro" : state.vehicleError ? "connection.adapterIntro" : "connection.connectedIntro");
  };

  const render = () => {
    clear(page);
    page.append(titleEl, leadEl);
    renderHead();
    renderFormArea();
    renderSteps();
    page.append(mainBox, stepsBox, logCardEl());
  };

  /** Short "first steps" card, until the user hides it. */
  const firstSteps = () => {
    let hidden = readText("firstStepsHidden") === "1";
    if (isDemo()) hidden = demoFirstStepsHidden ?? hidden;
    else demoFirstStepsHidden = undefined;
    const setHidden = (v: boolean) => {
      if (isDemo()) demoFirstStepsHidden = v;
      else {
        writeText("firstStepsHidden", v ? "1" : "0"); // if it fails, only for this session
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
      h("p", null, t("firstSteps.goalsIntro")),
      h(
        "div",
        { class: "goals" },
        h("a", { href: "#/diagnostics", class: "btn" }, t("firstSteps.goalFaults")),
        h("a", { href: "#/journey", class: "btn" }, t("firstSteps.goalConsumption")),
        h("a", { href: "#/prepurchase", class: "btn" }, t("firstSteps.goalUsedCar")),
      ),
      h(
        "ol",
        null,
        // With a car connected, trying without one is no longer a step.
        connected ? null : step("example", exampleButton("btn btn-ghost btn-sm")),
        connected ? null : step(
          "demo",
          form.kind === "demo"
            ? null
            : button(t("firstSteps.useDemo"), () => {
                form.kind = "demo";
                saveForm(form);
                syncKindButtons();
                renderFormArea();
                renderSteps();
                void doConnect();
              }, "ghost", { class: "btn btn-ghost btn-sm", disabled: state.connection === "connecting" }),
        ),
        step("dashboard", connected ? link("#/dashboard", t("nav.dashboard")) : null),
        step(isDemo() || !connected ? "codes" : "codesCar", connected ? link("#/diagnostics", t("nav.diagnostics")) : null),
        step("guided", connected ? link("#/guided", t("nav.guided")) : null),
        step("help", link("#/glossary", t("nav.glossary"))),
      ),
      button(t("firstSteps.hide"), () => setHidden(true), "ghost"),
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
    const request = ++portRequest;
    const current = () => !disposed && request === portRequest && form.kind === "serial" && state.connection === "disconnected";
    try {
      const result = await api.listPorts();
      if (!current()) return;
      ports = result;
    } catch (e) {
      if (!current()) return;
      toast(errorText(e), "error");
      ports = [];
    }
    renderFormArea();
  };

  const scanBle = async () => {
    if (scanning || state.connection !== "disconnected") return;
    const request = ++bleRequest;
    const current = () => !disposed && request === bleRequest && form.kind === "ble" && state.connection === "disconnected";
    scanning = true;
    renderFormArea();
    try {
      const devices = await api.scanBle(5);
      if (!current()) return;
      bleDevices = devices;
    } catch (e) {
      if (!current()) return;
      toast(errorText(e), "error");
      bleDevices = [];
    } finally {
      if (request === bleRequest) {
        scanning = false;
        if (current()) renderFormArea();
      }
    }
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
        shown.map((d) => {
          const itemLabel = h(
            "label",
            { class: `ble-item ${d.id === form.bleId ? "selected" : ""}` },
            h("input", {
              type: "radio",
              name: "ble",
              checked: d.id === form.bleId,
              onchange: (e: Event) => {
                if (!(e.target as HTMLInputElement).checked) return;
                form.bleId = d.id;
                form.bleName = d.name;
                saveForm(form);
                list.querySelectorAll(".ble-item").forEach((el) => el.classList.toggle("selected", el === itemLabel));
                if (connectBtn) connectBtn.disabled = !form.bleId || scanning || state.connection === "connecting";
              },
            }),
            h("strong", null, d.name || t("connection.bleNoName")),
            h("span", { class: "muted small mono" }, d.id),
            d.rssi !== null ? h("span", { class: "muted small" }, t("connection.bleSignal", { rssi: d.rssi })) : null,
          );
          return itemLabel;
        }),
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
              required: true,
              oninput: (e: Event) => {
                form.host = (e.target as HTMLInputElement).value.trim();
                if (connectBtn) connectBtn.disabled = !form.host || state.connection === "connecting";
              },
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
      form.kind === "demo" ? "" : connectionChoice("autoConnect").label,
      connectionChoice("autoReconnect").label,
    );

    connectBtn = button(t("common.connect"), doConnect, "primary", { class: "btn btn-primary btn-lg" });
    connectBtn.disabled =
      (form.kind === "tcp" && !form.host.trim()) || (form.kind === "serial" && !form.port) || (form.kind === "ble" && (!form.bleId || scanning)) || state.connection === "connecting";
    const actions = h("div", { class: "actions" }, connectBtn);
    if (state.connection === "connecting") {
      connectBtn.textContent = t("status.connecting");
      const cancel = button(t("common.cancel"), async () => {
        await busy(cancel, disconnectCurrent);
      }, "secondary");
      actions.append(cancel);
    }
    const stageBox = state.connection === "connecting"
      ? h(
          "div",
          { class: "alert alert-info", role: "status" },
          h("span", { class: "spinner", "aria-hidden": "true" }),
          h(
            "div",
            { class: "grow" },
            protocolStage,
            h("p", { class: "small muted" }, t("connection.stages.sequence")),
          ),
        )
      : null;
    const errorBox = state.connection === "disconnected" && lastConnectError
      ? h(
          "div",
          { class: "alert alert-warning", role: "alert" },
          h(
            "div",
            { class: "grow" },
            h("p", null, lastConnectError.text),
            lastConnectError.detail ? h("details", { class: "small muted" }, h("summary", null, t("connection.errorDetail")), lastConnectError.detail) : null,
          ),
          h(
            "div",
            { class: "actions" },
            button(t("connection.retryVehicle"), () => { void doConnect(); }, "secondary"),
            form.kind !== "demo"
              ? button(t("connection.tryDemo"), () => {
                  selectKind("demo");
                  void doConnect();
                }, "ghost")
              : null,
          ),
        )
      : null;
    const extras = [stageBox, errorBox].filter((x): x is HTMLDivElement => x !== null);
    if (form.kind === "demo") card.prepend(actions, ...extras);
    else card.append(actions, ...(stageBox ? [stageBox] : []), ignitionHint, ...(errorBox ? [errorBox] : []));
    showIgnitionHint();
    return card;
  };

  const doConnect = () => connectWith(form);

  const connectedCard = () => {
    const a = state.adapter!;
    const card = section(
      t("connection.connected", { transport: a.transport }),
      identification,
      quickCheckBox(),
      h(
        "details",
        { class: "help" },
        h("summary", null, t("connection.details")),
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
        h("dt", null, t("connection.rate"), " ", infoTip(t("connection.rateHelp"))),
        rateEl,
        h("dt", null, t("connection.protocolDetected")),
        h("dd", null, a.protocol || "—"),
        h("dt", null, t("connection.supportedPids"), " ", infoTip(t("dashboard.chooseHelp"))),
        h("dd", null, String(a.supported_pids.length)),
        a.unsupported_at.length ? h("dt", null, t("connection.unsupportedAt"), " ", infoTip(t("connection.unsupportedAtHelp"))) : null,
        a.unsupported_at.length ? h("dd", { class: "mono" }, a.unsupported_at.join(", ")) : null,
        ),
      ),
    );
    if (state.vehicleError) {
      const retry = button(t("connection.retryVehicle"), async () => {
        const { connectionId, linkRevision } = state;
        const established = !isDemo() && !awaitingIdentification();
        const info = await busy(retry, async () => {
          if (established) await setRecordingSuspended(connectionId, linkRevision, true);
          if (currentLink(connectionId, linkRevision)) return api.retryVehicle();
        });
        if (info && currentLink(connectionId, linkRevision) && state.adapter === a) {
          state.adapter = info;
          state.vehicleError = null;
          if (established) void recheckVehicle(info);
          else {
            emit("connection");
            void identifyVehicleAfterConnect();
          }
        }
      }, "primary");
      vehicleErrorMsg = h("p", null, t(state.polling ? "connection.vehicleWaiting" : "connection.vehicleNoResponse"));
      card.append(
        h("div", { class: "alert alert-warning" }, vehicleErrorMsg, h("p", { class: "small muted" }, errorText(state.vehicleError)), h("p", { class: "small" }, t("connection.kLineHint")), retry),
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

  /** The quick check read by itself on connecting: a traffic light in plain language. */
  const quickCheckBox = () => {
    const box = h("div", { class: "quick-check" });
    const fill = () => {
      clear(box);
      const result = quickCheckResult();
      if (quickCheckRunning()) {
        box.append(h("p", { class: "muted", role: "status" }, t("connection.quickCheck.running")));
        return;
      }
      if (!result) return;
      const again = button(t("connection.quickCheck.again"), () => startQuickCheck(), "ghost", { class: "btn btn-ghost btn-sm" });
      box.append(
        h("h3", null, t("connection.quickCheck.title")),
        checkView(result),
        h("div", { class: "row wrap" },
          // With codes, the button is beside them in the list.
          result.items.some((i) => i.id === "codes" && (i.status === "bad" || i.status === "warn"))
            ? null : h("a", { class: "btn btn-secondary btn-sm", href: "#/diagnostics" }, t("connection.quickCheck.details")),
          again),
      );
    };
    fill();
    // Updated on its own: a redraw of the card would close the open sections.
    quickOff?.();
    const offResult = on("quick-check", fill);
    const offLink = on("connection", fill);
    quickOff = () => { offResult(); offLink(); };
    return box;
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
            const result = await busy(b, () => api.sendRaw(`ATSIM${f.toUpperCase()}`, 1000));
            if (result !== undefined) toast(t(`link.demo.${f}Done`), "info");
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
  const shownFor = () => `${state.connection}|${state.adapter?.transport ?? ""}|${state.adapter?.supported_pids.length ?? 0}|${!!state.vehicleError}`;
  let shown = shownFor();
  const onConnection = () => {
    if (shownFor() === shown) {
      updateStage();
      renderHead();
      if (vehicleErrorMsg) vehicleErrorMsg.textContent = t(state.polling ? "connection.vehicleWaiting" : "connection.vehicleNoResponse");
      return;
    }
    shown = shownFor();
    render();
  };
  render();
  if (form.kind === "serial") refreshPorts();
  const offs = [on("connection", onConnection), on("car-save", renderHead), on("profile", renderHead), on("log", scheduleLog)];
  screenOpen = true;
  return () => {
    screenOpen = false;
    disposed = true;
    window.clearInterval(hintTicker);
    cancelAnimationFrame(logRaf);
    linkOff?.();
    quickOff?.();
    offs.forEach((f) => f());
  };
}
