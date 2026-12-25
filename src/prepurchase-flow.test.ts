import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { api, type AdapterInfo, type VehicleInfo } from "./api";
import { t } from "./i18n";
import { deleteCheck, loadChecks } from "./prepurchase";
import { setExportPrivacy } from "./privacy";
import { emit, state } from "./store";
import { mount } from "./views/prepurchase";
import { toggleRecording } from "./views/dashboard";
import { openReport } from "./views/sessions";

vi.mock("./views/sessions", () => ({ openReport: vi.fn() }));

class Element {
  children: unknown[] = [];
  parent?: Element;
  value = "";
  textContent = "";
  hidden = false;
  disabled = false;
  action?: (event?: unknown) => void | Promise<void>;

  constructor(readonly label = "", readonly root = false) {}

  get isConnected(): boolean {
    return this.root || !!this.parent?.isConnected;
  }

  append(...children: unknown[]) {
    for (const child of children.flat(Infinity)) {
      if (child instanceof Element) child.parent = this;
      this.children.push(child);
    }
  }

  clear() {
    for (const child of this.children) if (child instanceof Element) child.parent = undefined;
    this.children.length = 0;
  }

  addEventListener() {}
}

vi.mock("./ui", async (original) => ({
  ...await original<typeof import("./ui")>(),
  h: (_tag: string, props: { value?: string; hidden?: boolean; disabled?: boolean } | null, ...children: unknown[]) => {
    const el = new Element();
    el.value = props?.value ?? "";
    el.hidden = !!props?.hidden;
    el.disabled = !!props?.disabled;
    el.append(...children);
    return el;
  },
  button: (label: string, action: Element["action"], _kind?: string, opts?: { disabled?: boolean }) => {
    const el = new Element(label);
    el.action = action;
    el.disabled = !!opts?.disabled;
    return el;
  },
  infoTip: () => new Element(),
  notConnected: () => new Element(),
  clear: (el: Element) => el.clear(),
  busy: (_el: Element, task: () => Promise<unknown>) => task(),
  confirmSheet: vi.fn(async () => true),
}));

vi.mock("./views/dashboard", () => ({ toggleRecording: vi.fn() }));

const vin = "9BWAB45UXRT000123";
const adapter: AdapterInfo = {
  version: "ELM327", protocol: "CAN", protocol_number: "6", transport: "Serial",
  likely_clone: false, supported_pids: [], unsupported_at: [],
};
const vehicle: VehicleInfo = {
  adapter, identity: { vin, calibration_id: null, ecu_name: null }, vinInfo: null, batteryVoltage: 12.4,
};

function find(root: Element, label: string): Element | undefined {
  if (root.label === label) return root;
  for (const child of root.children) {
    if (!(child instanceof Element)) continue;
    const match = find(child, label);
    if (match) return match;
  }
}

async function click(root: Element, key: Parameters<typeof t>[0]) {
  const node = find(root, t(key));
  expect(node?.action, key).toBeTypeOf("function");
  await node?.action?.({ currentTarget: node });
}

beforeEach(() => {
  const data = new Map<string, string>();
  vi.stubGlobal("localStorage", { getItem: (key: string) => data.get(key) ?? null, setItem: (key: string, value: string) => data.set(key, value) });
  state.connection = "connected";
  state.connectionId = 1;
  state.adapter = adapter;
  state.link = null;
  state.vehicleError = null;
  state.identifyingVehicle = false;
  state.vehicle = null;
  vi.spyOn(api, "readPids").mockResolvedValue({ rpm: 0, odometer: 1000 });
  vi.spyOn(api, "readVehicleInfo").mockResolvedValue(vehicle);
  vi.spyOn(api, "readDtcs").mockResolvedValue({ stored: [], pending: [], permanent: [] });
  vi.spyOn(api, "readReadiness").mockResolvedValue({ mil_on: false, dtc_count: 0, compression_ignition: false, monitors: [] });
  vi.spyOn(api, "scanEcus").mockResolvedValue([]);
  vi.spyOn(api, "sendRaw").mockResolvedValue("OK");
  vi.spyOn(api, "setLive").mockResolvedValue(undefined);
});

afterEach(() => {
  setExportPrivacy("private");
  vi.clearAllMocks();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

it("keeps the demo result out of history when it reopens without the demo adapter", async () => {
  state.adapter = { ...adapter, transport: "Demo" };
  const root = new Element("", true);
  const unmount = mount(root as unknown as HTMLElement);
  await click(root, "prepurchase.start");
  await click(root, "prepurchase.next");
  await click(root, "prepurchase.off.read");
  await click(root, "prepurchase.next");
  await click(root, "prepurchase.skipStep");
  await click(root, "prepurchase.drive.skip");
  expect(loadChecks()).toEqual([]);
  unmount();

  state.connection = "disconnected";
  state.adapter = null;
  const reopened = new Element("", true);
  const closeReopened = mount(reopened as unknown as HTMLElement);
  expect(loadChecks()).toEqual([]);
  await click(reopened, "prepurchase.result.backStart");
  closeReopened();
});

it("blocks further steps if the VIN changes on the same link", async () => {
  state.vehicle = vehicle;
  vi.mocked(api.readVehicleInfo).mockResolvedValueOnce({ ...vehicle, identity: { ...vehicle.identity, vin: "9BWAB45UXRT000456" } });
  const root = new Element("", true);
  const close = mount(root as unknown as HTMLElement);
  await click(root, "prepurchase.start");
  await click(root, "prepurchase.next");
  await click(root, "prepurchase.off.read");
  expect(state.vehicle).toBe(vehicle);
  expect(api.readDtcs).not.toHaveBeenCalled();
  expect(find(root, t("prepurchase.next"))).toBeUndefined();
  await click(root, "prepurchase.toResult");
  await click(root, "prepurchase.result.backStart");
  close();
});

it("does not recreate a deleted check when the result screen reopens", async () => {
  state.carSave = "saving";
  const root = new Element("", true);
  const close = mount(root as unknown as HTMLElement);
  for (const key of ["prepurchase.start", "prepurchase.next", "prepurchase.off.read", "prepurchase.next", "prepurchase.skipStep", "prepurchase.drive.skip"] as const) {
    await click(root, key);
  }
  close();
  expect(deleteCheck(loadChecks()[0].id)).toBe(true);
  const reopened = new Element("", true);
  const stop = mount(reopened as unknown as HTMLElement);
  expect(loadChecks()).toEqual([]);
  await click(reopened, "prepurchase.result.backStart");
  stop();
  state.carSave = "pending";
});

it("stops a pending pre-purchase read when it loses its vehicle link", async () => {
  const root = new Element("", true);
  const unmount = mount(root as unknown as HTMLElement);
  await click(root, "prepurchase.start");
  await click(root, "prepurchase.next");
  let release!: (info: VehicleInfo) => void;
  const requested = new Promise<void>((resolve) => vi.mocked(api.readVehicleInfo).mockImplementationOnce(() => {
    resolve();
    return new Promise((reply) => { release = reply; });
  }));
  const reading = click(root, "prepurchase.off.read");
  await requested;

  ++state.linkRevision;
  emit("connection");
  release(vehicle);
  await reading;
  expect(state.vehicle).toBeNull();
  expect(api.readDtcs).not.toHaveBeenCalled();
  expect(find(root, t("prepurchase.next"))).toBeUndefined();
  await click(root, "prepurchase.toResult");
  expect(loadChecks()[0]?.vin).toBeUndefined();
  await click(root, "prepurchase.result.backStart");
  unmount();
});

it("keeps idleStep mounted during cranking link recovery and updates linkRevision when the same vehicle returns", async () => {
  const root = new Element("", true);
  const unmount = mount(root as unknown as HTMLElement);
  await click(root, "prepurchase.start");
  await click(root, "prepurchase.next");
  await click(root, "prepurchase.off.read");
  await click(root, "prepurchase.next");

  const skipBtnBefore = find(root, t("prepurchase.skipStep"));
  expect(skipBtnBefore).toBeDefined();

  // Cranking causes adapter reset / link recovery and bumps linkRevision
  state.linkRevision += 1;
  state.link = { state: "recovering", connectionId: state.connectionId, linkRevision: state.linkRevision, attempt: 1, nextInS: 1, adapter: null, error: null };
  emit("link");
  emit("connection");

  // idleStep was NOT unmounted (same skip button instance remains connected)
  expect(find(root, t("prepurchase.skipStep"))).toBe(skipBtnBefore);
  expect(skipBtnBefore?.isConnected).toBe(true);

  // Same vehicle returns
  state.link = null;
  emit("link");
  emit("connection");

  expect(find(root, t("prepurchase.skipStep"))).toBe(skipBtnBefore);
  expect(find(root, t("prepurchase.vehicleChanged"))).toBeUndefined();

  await click(root, "prepurchase.skipStep");
  await click(root, "prepurchase.drive.skip");
  await click(root, "prepurchase.result.backStart");
  unmount();
});

it("applies the current privacy setting to reports opened from the result and history", async () => {
  state.carSave = "saving";
  const root = new Element("", true);
  const unmount = mount(root as unknown as HTMLElement);
  try {
    await click(root, "prepurchase.start");
    await click(root, "prepurchase.next");
    await click(root, "prepurchase.off.read");
    await click(root, "prepurchase.next");
    await click(root, "prepurchase.skipStep");
    await click(root, "prepurchase.drive.skip");
    expect(loadChecks()[0]?.vin).toBe(vin);

    await click(root, "prepurchase.reportButton");
    expect(openReport).toHaveBeenLastCalledWith(expect.not.stringContaining(vin), "obd2-pre-compra", undefined, false, false);
    setExportPrivacy("full");
    await click(root, "prepurchase.reportButton");
    expect(openReport).toHaveBeenLastCalledWith(expect.stringContaining(vin), "obd2-pre-compra", undefined, false, false);

    await click(root, "prepurchase.result.backStart");
    await click(root, "prepurchase.history.open");
    await click(root, "prepurchase.reportButton");
    expect(openReport).toHaveBeenLastCalledWith(expect.stringContaining(vin), "obd2-pre-compra");
    setExportPrivacy("private");
    await click(root, "prepurchase.reportButton");
    expect(openReport).toHaveBeenLastCalledWith(expect.not.stringContaining(vin), "obd2-pre-compra");
    expect(loadChecks()[0]?.vin).toBe(vin);
    await click(root, "prepurchase.back");
  } finally {
    state.carSave = "pending";
    unmount();
  }
});
/** The adapter restarts by itself (or loses the link) and comes back with `info`. */
function dropLink() {
  state.linkRevision += 1;
  state.link = { state: "reconnecting", connectionId: state.connectionId, linkRevision: state.linkRevision, attempt: 1, nextInS: 2, adapter: null, error: null };
  emit("link");
  emit("connection");
}

function linkBack(info: VehicleInfo | null = state.vehicle) {
  state.link = null;
  state.vehicle = info;
  emit("link");
  emit("connection");
}

async function untilDrive(root: Element) {
  for (const key of ["prepurchase.start", "prepurchase.next", "prepurchase.off.read", "prepurchase.next", "prepurchase.skipStep"] as const) await click(root, key);
}

const report = (id: string) => ({ session: { id }, duration_s: 600, findings: [], diagnostics: [], stats: [{ key: "coolant_temp", max: 97 }] }) as never;

function recordDrive() {
  vi.mocked(toggleRecording).mockImplementation(async () => {
    state.recording = { ...state.recording, recording: !state.recording.recording, activeId: state.recording.recording ? null : "drive-1", startedAtUnixMs: 1 };
    return state.recording;
  });
  return vi.spyOn(api, "recordingReport").mockImplementation(async (_file, id) => report(id!));
}

it.each(["back", "silent", "disconnected"])("analyzes the test drive after the link fell (%s)", async (end) => {
  const asked = recordDrive();
  const connectionId = state.connectionId;
  const root = new Element("", true);
  const close = mount(root as unknown as HTMLElement);
  try {
    await untilDrive(root);
    await click(root, "prepurchase.drive.start");
    await vi.waitFor(() => expect(find(root, t("prepurchase.drive.stop"))).toBeDefined());
    dropLink();
    expect(find(root, t("prepurchase.drive.stop"))).toBeDefined();
    if (end === "back") linkBack();
    if (end === "silent") {
      state.vehicleError = { code: "no_data" } as never;
      linkBack();
    }
    if (end === "disconnected") {
      state.connection = "disconnected";
      state.connectionId++;
      linkBack();
    }
    await click(root, "prepurchase.drive.stop");
    await vi.waitFor(() => expect(find(root, t("prepurchase.result.backStart"))).toBeDefined());
    expect(asked).toHaveBeenCalledWith(undefined, "drive-1");
    await click(root, "prepurchase.result.backStart");
  } finally {
    state.connectionId = connectionId;
    state.recording = { ...state.recording, recording: false, activeId: null };
    close();
  }
});

it("waits for the car before the drive starts and goes on when the same one returns", async () => {
  const root = new Element("", true);
  const close = mount(root as unknown as HTMLElement);
  await untilDrive(root);
  dropLink();
  expect(find(root, t("prepurchase.drive.start"))).toBeUndefined();
  expect(find(root, t("prepurchase.toResult"))).toBeDefined();
  linkBack();
  expect(find(root, t("prepurchase.drive.start"))).toBeDefined();
  await click(root, "prepurchase.drive.skip");
  await click(root, "prepurchase.result.backStart");
  close();
});

it.each([
  ["another car", { ...vehicle, identity: { ...vehicle.identity, vin: "9BWAB45UXRT000456" } }],
  ["a car that does not tell its VIN", { ...vehicle, identity: { ...vehicle.identity, vin: null } }],
])("does not go on with %s after a drop", async (_name, info) => {
  const root = new Element("", true);
  const close = mount(root as unknown as HTMLElement);
  await untilDrive(root);
  dropLink();
  linkBack(info);
  expect(find(root, t("prepurchase.drive.start"))).toBeUndefined();
  expect(find(root, t("prepurchase.result.newCheck"))).toBeDefined();
  await click(root, "prepurchase.toResult");
  await click(root, "prepurchase.result.backStart");
  close();
});

it("starts the first reading after a drop that came before it", async () => {
  const root = new Element("", true);
  const close = mount(root as unknown as HTMLElement);
  await click(root, "prepurchase.start");
  await click(root, "prepurchase.next");
  dropLink();
  expect(find(root, t("prepurchase.off.read"))).toBeUndefined();
  linkBack();
  await click(root, "prepurchase.off.read");
  expect(api.readDtcs).toHaveBeenCalled();
  await click(root, "prepurchase.cancel");
  close();
});

it("leaves the wait screen and returns to idle when a silent car answers again", async () => {
  const root = new Element("", true);
  const close = mount(root as unknown as HTMLElement);
  for (const key of ["prepurchase.start", "prepurchase.next", "prepurchase.off.read", "prepurchase.next"] as const) await click(root, key);
  expect(find(root, t("prepurchase.skipStep"))).toBeDefined();

  // Car stops answering: idleStep is replaced by waitView.
  state.vehicleError = { code: "no_data" } as never;
  emit("connection");
  expect(find(root, t("prepurchase.skipStep"))).toBeUndefined();
  expect(find(root, t("prepurchase.toResult"))).toBeDefined();

  // Same car answers again: must redraw back into idleStep, not stay stuck on waitView.
  state.vehicleError = null;
  state.linkRevision += 1;
  emit("connection");
  expect(find(root, t("prepurchase.skipStep"))).toBeDefined();

  await click(root, "prepurchase.skipStep");
  await click(root, "prepurchase.drive.skip");
  await click(root, "prepurchase.result.backStart");
  close();
});

it("does not keep idle running if the car stops reporting its VIN after a drop", async () => {
  const root = new Element("", true);
  const close = mount(root as unknown as HTMLElement);
  for (const key of ["prepurchase.start", "prepurchase.next", "prepurchase.off.read", "prepurchase.next"] as const) await click(root, key);
  dropLink();
  linkBack({ ...vehicle, identity: { ...vehicle.identity, vin: null } });
  expect(find(root, t("prepurchase.skipStep"))).toBeUndefined();
  expect(find(root, t("prepurchase.result.newCheck"))).toBeDefined();
  await click(root, "prepurchase.toResult");
  await click(root, "prepurchase.result.backStart");
  close();
});

it("ignores a delayed drive recording start after the user already skipped to result", async () => {
  let resolveStart!: (value: typeof state.recording) => void;
  vi.mocked(toggleRecording).mockImplementationOnce(() => new Promise((resolve) => { resolveStart = resolve; }));
  const root = new Element("", true);
  const close = mount(root as unknown as HTMLElement);
  try {
    await untilDrive(root);
    const starting = click(root, "prepurchase.drive.start");
    await click(root, "prepurchase.drive.skip");
    expect(find(root, t("prepurchase.result.backStart"))).toBeDefined();
    resolveStart({ ...state.recording, recording: true, activeId: "late-drive", startedAtUnixMs: 1 });
    await starting;
    expect(find(root, t("prepurchase.result.backStart"))).toBeDefined();
    expect(find(root, t("prepurchase.drive.stop"))).toBeUndefined();
    await click(root, "prepurchase.result.backStart");
  } finally {
    state.recording = { ...state.recording, recording: false, activeId: null };
    close();
  }
});
