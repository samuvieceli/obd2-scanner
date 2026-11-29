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
    const { state, setDashboardPanel, readKeys } = await import("./store");
    state.adapter = {
      version: "ELM327", protocol: "CAN", protocol_number: "6", transport: "test", likely_clone: false,
      supported_pids: [0x72], unsupported_at: [], unsupported_pid_keys: ["wastegate_b"],
    };
    state.catalog = ["wastegate_a", "wastegate_cmd_a", "wastegate_b"].map((key) => ({
      key, pid: 0x72, unit: "%", min: 0, max: 100, category: "air",
    }));
    state.blackbox = false;
    setDashboardPanel(["wastegate_a", "wastegate_cmd_a", "wastegate_b"], true);
    state.unavailableLiveKeys.add("wastegate_cmd_a");
    expect(readKeys()).toEqual(["wastegate_a"]);
    expect(state.selectedKeys).toEqual(["wastegate_a", "wastegate_cmd_a", "wastegate_b"]);
    state.unavailableLiveKeys.clear();
    expect(readKeys()).toEqual(["wastegate_a", "wastegate_cmd_a"]);
  });
});
