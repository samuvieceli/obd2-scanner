// @vitest-environment happy-dom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { HistoryEntry, HistoryVehicle } from "./history";
import { setLang, t } from "./i18n";
import { FIRST_PROFILE, newProfile, savePrefs } from "./prefs";
import { diagnosticRequest, invalidateDiagnostics } from "./reading-context";
import { on, state } from "./store";

const mocks = vi.hoisted(() => ({
  setLive: vi.fn(),
  performanceEvent: vi.fn(),
  readReadiness: vi.fn(),
  scanEcus: vi.fn(),
  readVehicleInfo: vi.fn(),
}));

vi.mock("./api", () => ({
  isTauri: () => false,
  api: {
    setLive: mocks.setLive,
    performanceEvent: mocks.performanceEvent,
    readReadiness: mocks.readReadiness,
    scanEcus: mocks.scanEcus,
    readVehicleInfo: mocks.readVehicleInfo,
  },
}));
vi.mock("./views/connection", () => ({ recheckVehicle: vi.fn().mockResolvedValue(false) }));

import { reportFuelContext } from "./history";
import { buildReportHtml } from "./views/report";
import { mount as mountPerformance } from "./views/performance";
import { mount as mountVehicle } from "./views/vehicle";

const realAdapter = {
  transport: "Serial COM3", version: "ELM327 v1.5", protocol: "ISO 15765-4 CAN",
  protocol_number: "6", battery_v: 12.6, supported_pids: [], unsupported_at: [], likely_clone: false,
} as NonNullable<typeof state.adapter>;

const entryFor = (vehicle: HistoryVehicle, baseline?: HistoryEntry["baseline"]): HistoryEntry => ({
  id: "session:11111111-1111-4111-8111-111111111111", kind: "session", vehicle,
  startedAtUnixMs: 1_764_411_673_000, endedAtUnixMs: 1_764_411_773_000, durationMs: 100_000,
  saved: false, revision: 1, baseline,
});

const baseReport = () => ({
  app_version: "0.9.0", started_at_unix_ms: 1_764_411_673_000, adapter: "ELM327", protocol: "CAN",
  vehicle: { vin: null, calibration_id: null, ecu_name: null }, duration_s: 60, frames: 60,
  marks: [], events: [], diagnostics: [],
  stats: [{ key: "rpm", unit: "rpm", min: 700, avg: 1800, max: 3200, count: 60 }],
  findings: [], charts: [],
});

const flush = async () => { await Promise.resolve(); await Promise.resolve(); await new Promise((r) => setTimeout(r, 0)); };

beforeEach(() => {
  vi.resetAllMocks();
  setLang("pt-BR");
  document.body.innerHTML = "";
  state.connection = "connected";
  state.connectionId = 1;
  state.linkRevision = 1;
  state.vehicleEpoch = 1;
  state.adapter = realAdapter;
  state.vehicle = null;
  state.vehicleError = null;
  state.link = null;
  state.playback = null;
  state.polling = false;
  state.carSave = "saving";
  state.readiness = null;
  state.ecus = null;
  state.identifyingVehicle = false;
  state.recheckingVehicle = false;
  mocks.setLive.mockResolvedValue(undefined);
  mocks.performanceEvent.mockResolvedValue(true);
});

afterEach(() => {
  state.connection = "disconnected";
  state.adapter = null;
  state.polling = false;
  document.body.innerHTML = "";
});

describe("M13: historical fuel context in reports", () => {
  it("uses recorded fuel or identified owner profile, never another active profile or unknown baseline", () => {
    const carA = { ...newProfile("Carro A", FIRST_PROFILE), fuel: "ethanol" as const, vin: "1HGCM82633A000001" };
    const carB = { ...newProfile("Carro B", "car-b"), fuel: "gasoline" as const, vin: "1HGCM82633A000002" };
    savePrefs({ profiles: [carA, carB], activeProfile: carA.id });

    // Car A active, archived item belongs to Car B without recorded baseline fuel -> uses Car B, not Car A.
    const archivedB = entryFor({ vin: carB.vin, profileId: carB.id, profileName: carB.name, timeZone: "UTC", demo: false });
    expect(reportFuelContext(archivedB)).toBe("gasoline");

    // Detected ethanol blend overrides profile fuel.
    const flexItem = entryFor(archivedB.vehicle, { ethanolPercent: 78, dtcCount: 0 });
    expect(reportFuelContext(flexItem)).toBe("flex_ethanol");

    // Removed profile without recorded fuel -> unknown (null), never falls back to active Car A.
    const removed = entryFor({ vin: null, profileId: "deleted-id", profileName: "Antigo", timeZone: "UTC", demo: false });
    expect(reportFuelContext(removed)).toBeNull();

    // External file (null item) -> unknown (null).
    expect(reportFuelContext(null)).toBeNull();

    // Report with unknown fuel omits comparison instead of treating baselines as equivalent.
    const htmlUnknown = buildReportHtml(baseReport(), "externo", {
      currentFuel: null,
      baselines: [
        { avgRpm: 1500, fuelType: "gasoline", dtcCount: 0 },
        { avgRpm: 1550, fuelType: "gasoline", dtcCount: 0 },
        { avgRpm: 1600, fuelType: "gasoline", dtcCount: 0 },
      ],
    });
    expect(htmlUnknown).toContain(t("report.historyCompareUnknownFuel"));
    expect(htmlUnknown).not.toContain(t("report.historyCompareDesc", { count: 3 }));

    // Known fuel does not match baselines with unknown fuelType.
    const htmlKnown = buildReportHtml(baseReport(), "carro-b", {
      currentFuel: "gasoline",
      baselines: [
        { avgRpm: 1500, fuelType: null, dtcCount: 0 },
        { avgRpm: 1550, fuelType: null, dtcCount: 0 },
        { avgRpm: 1600, fuelType: "gasoline", dtcCount: 0 },
      ],
    });
    expect(htmlKnown).toContain(t("report.historyCompareNeedMore", { have: 1 }));
  });
});

describe("M14: performance screen notifies effective polling changes on enter and leave", () => {
  it("emits connection on enter, on successful restore, and on failed restore", async () => {
    savePrefs({ profiles: [newProfile("Carro A", FIRST_PROFILE)], activeProfile: FIRST_PROFILE });
    const events: boolean[] = [];
    const off = on("connection", () => events.push(state.polling));
    try {
      const root = document.createElement("div");
      document.body.append(root);
      const unmount = mountPerformance(root);
      await flush();
      expect(state.polling).toBe(true);
      expect(events).toEqual([true]);

      // Leave with restore succeeding -> polling returns to false and notifies.
      unmount?.();
      await flush();
      expect(state.polling).toBe(false);
      expect(events).toEqual([true, false]);

      // Enter again, leave with restore failing -> still notifies real polling state (true).
      events.length = 0;
      const unmountFail = mountPerformance(root);
      await flush();
      expect(state.polling).toBe(true);
      mocks.setLive.mockRejectedValueOnce(new Error("link busy"));
      unmountFail?.();
      await flush();
      expect(state.polling).toBe(true);
      expect(events).toEqual([true, true]);
    } finally {
      off();
    }
  });
});

describe("M15: readiness and ECU responses ignore out-of-order, cleared, reconnected and unmounted replies", () => {
  it("invalidates in-flight readiness on clear codes and ignores out-of-order / reconnected replies", () => {
    const first = diagnosticRequest("readiness");
    const second = diagnosticRequest("readiness");
    expect(first()).toBe(false);
    expect(second()).toBe(true);

    // Clearing DTCs calls invalidateDiagnostics(), which must also invalidate readiness.
    const ecus = diagnosticRequest("ecus");
    expect(ecus()).toBe(true);
    invalidateDiagnostics();
    expect(ecus()).toBe(false);
    expect(second()).toBe(false);

    // Reconnection bumps linkRevision and invalidates a fresh readiness request.
    const third = diagnosticRequest("readiness");
    expect(third()).toBe(true);
    state.linkRevision += 1;
    expect(third()).toBe(false);
  });

  it("vehicle screen discards readiness and ECU responses arriving after unmount or invalidation", async () => {
    let resolveReady!: (v: unknown) => void;
    mocks.readReadiness.mockReturnValueOnce(new Promise((r) => { resolveReady = r; }));
    const root = document.createElement("div");
    document.body.append(root);
    const unmount = mountVehicle(root);
    expect(mocks.readReadiness).toHaveBeenCalledTimes(1);

    // Unmount before readiness resolves -> stale response must not populate state.readiness.
    unmount?.();
    resolveReady({ mil_on: false, dtc_count: 0, compression_ignition: false, monitors: [] });
    await flush();
    expect(state.readiness).toBeNull();
  });
});
