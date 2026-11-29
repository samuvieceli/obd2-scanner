import { afterEach, describe, expect, it, vi } from "vitest";

function localSettings(initial: Record<string, string> = {}) {
  const data = new Map(Object.entries(initial));
  vi.stubGlobal("localStorage", {
    getItem: (key: string) => data.get(key) ?? null,
    setItem: (key: string, value: string) => void data.set(key, value),
  });
}

afterEach(() => {
  vi.unstubAllGlobals();
  vi.resetModules();
});

describe("selected dashboard parameters", () => {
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
    state.blackbox = false;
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
});
