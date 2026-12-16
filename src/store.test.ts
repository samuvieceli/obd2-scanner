import { afterEach, describe, expect, it, vi } from "vitest";

function localSettings(initial: Record<string, string> = {}) {
  const data = new Map(Object.entries(initial));
  vi.stubGlobal("localStorage", {
    getItem: (key: string) => data.get(key) ?? null,
    setItem: (key: string, value: string) => void data.set(key, value),
    removeItem: (key: string) => void data.delete(key),
  });
}

afterEach(() => {
  vi.unstubAllGlobals();
  vi.resetModules();
});

describe("selected dashboard parameters", () => {
  it("restores explicit preset choices and drops their identity on manual edits", async () => {
    localSettings();
    const first = await import("./store");
    first.setDashboardPanel(["rpm"], false, null, "purge");
    first.setChartKeys(["rpm"], "acceleration");

    vi.resetModules();
    const next = await import("./store");
    expect(next.state.dashboardPreset).toBe("purge");
    expect(next.state.chartPreset).toBe("acceleration");
    next.setDashboardPanel(["rpm"], true);
    next.setChartKeys(["rpm"]);

    vi.resetModules();
    const edited = await import("./store");
    expect(edited.state.dashboardPreset).toBeNull();
    expect(edited.state.chartPreset).toBeNull();
  });

  it("a first use has no panel chosen yet; any choice, or an older one, counts", async () => {
    localSettings();
    const fresh = await import("./store");
    expect(fresh.panelChosen()).toBe(false);
    fresh.setLiveKeys(["speed"]);
    expect(fresh.panelChosen()).toBe(true);

    vi.resetModules();
    localSettings({ liveKeys: '["rpm"]' });
    expect((await import("./store")).panelChosen()).toBe(true);
  });

  it("keeps the old selection on upgrade and restores it after using a preset and reopening", async () => {
    localSettings({ liveKeys: '["rpm","intake_map"]' });
    const first = await import("./store");
    first.setDashboardPanel(["speed"], false);
    expect(first.state.liveKeys).toEqual(["speed"]);

    vi.resetModules();
    const next = await import("./store");
    expect(next.state.selectedPanelActive).toBe(false);
    expect(next.state.liveKeys).toEqual(["speed"]);
    next.setDashboardPanel(next.state.selectedKeys, true);
    expect(next.state.liveKeys).toEqual(["rpm", "intake_map"]);
  });

  it("keeps a deliberately empty selection across restarts", async () => {
    localSettings();
    const first = await import("./store");
    first.setDashboardPanel([], true);
    vi.resetModules();
    const next = await import("./store");
    expect(next.state.selectedPanelActive).toBe(true);
    expect(next.state.selectedKeys).toEqual([]);
    expect(next.state.liveKeys).toEqual([]);
  });

  it("opens a named layout without replacing the manual selection or requesting unsupported sensors", async () => {
    localSettings();
    const { state, setDashboardPanel, displayKeys, readKeys } = await import("./store");
    state.adapter = {
      version: "ELM327", protocol: "CAN", protocol_number: "6", transport: "test", likely_clone: false,
      supported_pids: [0x0c, 0x05], unsupported_at: [],
    };
    state.catalog = [
      { key: "coolant_temp", pid: 0x05 },
      { key: "rpm", pid: 0x0c },
      { key: "speed", pid: 0x0d },
    ].map((entry) => ({ ...entry, unit: "", min: 0, max: 100, category: "engine" as const }));
    state.connection = "connected";
    setDashboardPanel(["rpm"], true);
    setDashboardPanel(["coolant_temp", "speed"], false, "Arrefecimento");
    expect(state.savedPanelTitle).toBe("Arrefecimento");
    expect(displayKeys()).toEqual(["coolant_temp"]);
    expect(readKeys()).not.toContain("speed");
    setDashboardPanel(state.selectedKeys, true);
    expect(state.savedPanelTitle).toBeNull();
    expect(displayKeys()).toEqual(["rpm"]);
  });

  it("tries unconfirmed readings from a restored saved layout and keeps ready layouts confirmed-only", async () => {
    const keys = ["rpm", "oil_temp"];
    localSettings({
      liveKeys: JSON.stringify(keys),
      prefs: JSON.stringify({ savedPanels: [{ title: "Motor", keys }] }),
    });
    const { state, displayKeys, readKeys, setDashboardPanel } = await import("./store");
    state.connection = "connected";
    state.adapter = {
      version: "ELM327", protocol: "CAN", protocol_number: "6", transport: "test", likely_clone: false,
      supported_pids: [0x0c], unsupported_at: [], unconfirmed_pid_from: 0x41,
    };
    state.catalog = [{ key: "rpm", pid: 0x0c }, { key: "oil_temp", pid: 0x5c }]
      .map((signal) => ({ ...signal, unit: "", min: 0, max: 100, category: "engine" as const }));

    expect(displayKeys()).toEqual(keys);
    expect(readKeys()).toEqual(keys);

    setDashboardPanel(keys, false, null, "full");
    expect(displayKeys()).toEqual(["rpm"]);
    expect(readKeys()).toEqual(["rpm"]);
  });

  it("requests only confirmed problem signals and restores the previous readings when focus ends", async () => {
    localSettings();
    const { state, setDashboardPanel, setChartKeys, setProblemPanel, readKeys, displayKeys } = await import("./store");
    state.adapter = {
      version: "ELM327", protocol: "CAN", protocol_number: "6", transport: "test", likely_clone: false,
      supported_pids: [0x05, 0x0c, 0x0d, 0x42], unsupported_at: [], unconfirmed_pid_from: 0x41,
    };
    state.catalog = [
      { key: "coolant_temp", pid: 0x05 },
      { key: "rpm", pid: 0x0c },
      { key: "speed", pid: 0x0d },
      { key: "module_voltage", pid: 0x42 },
      { key: "oil_temp", pid: 0x5c },
    ].map((entry) => ({ ...entry, unit: "", min: 0, max: 100, category: "engine" as const }));
    state.connection = "connected";
    setDashboardPanel(["rpm"], true);
    setDashboardPanel(["speed"], false);
    setChartKeys(["module_voltage"]);
    const normal = readKeys();
    expect(normal).toContain("speed");
    expect(normal).toContain("module_voltage");

    setProblemPanel("overheating");
    expect(displayKeys()).toEqual(["coolant_temp", "speed"]);
    expect(readKeys()).toEqual(displayKeys());
    expect(readKeys(true)).toContain("rpm");
    state.extraKeys = ["rpm", "battery_voltage"];
    expect(readKeys()).toEqual(state.extraKeys);
    state.extraKeys = [];
    expect(readKeys()).toEqual(["coolant_temp", "speed"]);

    setProblemPanel(null);
    expect(displayKeys()).toEqual(["speed"]);
    expect(readKeys()).toEqual(normal);
    expect(state.selectedKeys).toEqual(["rpm"]);
    expect(state.chartKeys).toEqual(["module_voltage"]);

    setProblemPanel("overheating");
    setDashboardPanel(["rpm"], true);
    expect(state.problemPanel).toBeNull();
    expect(displayKeys()).toEqual(["rpm"]);
  });

  it("keeps unavailable choices saved without requesting them from the car", async () => {
    localSettings();
    const { state, setDashboardPanel, setChartKeys, readKeys, displayKeys, pushFrame, shownValue, recentValues, supportStatus } =
      await import("./store");
    state.adapter = {
      version: "ELM327", protocol: "CAN", protocol_number: "6", transport: "test", likely_clone: false,
      supported_pids: [0x72], unsupported_at: [], unsupported_pid_keys: ["wastegate_b"],
      unconfirmed_pid_from: 0x81,
    };
    state.catalog = ["wastegate_a", "wastegate_cmd_a", "wastegate_b"].map((key) => ({
      key, pid: 0x72, unit: "%", min: 0, max: 100, category: "air",
    }));
    state.catalog.push({ key: "unknown", pid: 0x85, unit: "%", min: 0, max: 100, category: "air" });
    state.connection = "connected";
    state.polling = true;
    const selected = ["wastegate_a", "wastegate_cmd_a", "wastegate_b", "unknown"];
    setDashboardPanel(selected, true);
    setChartKeys(["wastegate_cmd_a"]);
    expect(supportStatus("unknown")).toBe("unconfirmed");
    expect(supportStatus("wastegate_b")).toBe("unsupported");
    expect(readKeys()).toEqual(["wastegate_a", "wastegate_cmd_a", "unknown"]);

    pushFrame({ t_ms: 100, values: { wastegate_cmd_a: 12 }, missing: [], deferred: [], rate_hz: 10 });
    pushFrame({ t_ms: 200, values: {}, missing: ["wastegate_cmd_a"], deferred: ["wastegate_cmd_a"], rate_hz: 10 });
    expect(shownValue("wastegate_cmd_a")).toBeUndefined();
    expect(recentValues()).toEqual({});
    expect(displayKeys()).toContain("wastegate_cmd_a");
    expect(state.selectedKeys).toEqual(selected);
    expect(state.chartKeys).toEqual(["wastegate_cmd_a"]);

    pushFrame({ t_ms: 300, values: { wastegate_cmd_a: 0, unknown: 5 }, missing: [], deferred: [], rate_hz: 10 });
    expect(shownValue("wastegate_cmd_a")).toBe(0);
    state.vehicleError = { code: "unable_to_connect", message: "" };
    expect(shownValue("wastegate_cmd_a")).toBeUndefined();
    state.vehicleError = null;
    expect(recentValues()).toEqual({ wastegate_cmd_a: 0, unknown: 5 });
    expect(state.history.get("wastegate_cmd_a")?.v).toEqual([12, null, 0]);
    expect(supportStatus("unknown")).toBe("supported");
  });

  it("requests consumption inputs on demand, shares speed and retries a failed ECU reading with a fallback", async () => {
    localSettings();
    const { state, setDashboardPanel, setChartKeys, setProblemPanel, readKeys, pushFrame } = await import("./store");
    const { profile, savePrefs, saveProfile } = await import("./prefs");
    state.catalog = [
      { key: "speed", pid: 0x0d }, { key: "fuel_rate", pid: 0x5e }, { key: "maf", pid: 0x10 },
      { key: "ethanol_percent", pid: 0x52 }, { key: "coolant_temp", pid: 0x05 },
    ].map((entry) => ({ ...entry, unit: "", min: 0, max: 100, category: "engine" as const }));
    state.adapter = {
      version: "ELM327", protocol: "CAN", protocol_number: "6", transport: "test", likely_clone: false,
      supported_pids: state.catalog.map(({ pid }) => pid), unsupported_at: [],
    };
    setDashboardPanel(["speed"], true);
    expect(readKeys()).toEqual(["speed"]);
    setChartKeys(["calc_economy"]);
    expect(readKeys()).toEqual(["speed", "fuel_rate"]);

    pushFrame({ t_ms: 100, values: { speed: 20 }, missing: ["fuel_rate"], deferred: ["fuel_rate"], rate_hz: 10 });
    expect(readKeys()).toEqual(["speed", "fuel_rate", "maf", "ethanol_percent"]);
    pushFrame({ t_ms: 200, values: { fuel_rate: 0 }, missing: [], deferred: [], rate_hz: 10 });
    expect(readKeys()).toEqual(["speed", "fuel_rate"]);

    setChartKeys(null);
    savePrefs({ tripComputer: true });
    expect(readKeys()).toEqual(["speed", "fuel_rate"]);
    setProblemPanel("overheating");
    expect(readKeys()).toEqual(["coolant_temp", "speed"]);

    setProblemPanel(null);
    state.adapter.supported_pids = state.adapter.supported_pids.filter((pid) => pid !== 0x5e);
    saveProfile({ fuel: "diesel" });
    expect(readKeys()).toEqual(["speed"]);

    state.journeyActive = true;
    state.journeyFuel = { profileId: profile().id, fuel: "auto" };
    expect(readKeys()).toEqual(["speed", "coolant_temp", "ethanol_percent", "battery_voltage", "maf"]);
  });
});
