// @vitest-environment happy-dom
import { expect, it, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import { api } from "./api";
import { state } from "./store";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

it("binds each adapter request to its connection and physical link at dispatch", async () => {
  vi.mocked(invoke).mockResolvedValue({ stored: [], pending: [], permanent: [] });
  Object.assign(state, { connectionId: 41, linkRevision: 7 });
  const requests = [
    api.retryVehicle(), api.testAdapter(), api.scanEcus(), api.readVehicleInfo(),
    api.sendRaw("ATRV", 1000), api.restoreAdapter(), api.readDtcs("pt-BR"),
    api.readFreezeFrame("pt-BR"), api.readReadiness(), api.readPids(["rpm"]),
  ];
  state.linkRevision++;
  await Promise.all(requests);
  expect(vi.mocked(invoke).mock.calls.map(([cmd]) => cmd)).toEqual([
    "retry_vehicle", "test_adapter", "scan_ecus", "read_vehicle_info", "send_raw",
    "restore_adapter", "read_dtcs", "read_freeze_frame", "read_readiness", "read_pids",
  ]);
  for (const [, args] of vi.mocked(invoke).mock.calls) {
    expect(args).toMatchObject({ connectionId: 41, linkRevision: 7 });
  }
  await api.sendRaw("ATI");
  expect(invoke).toHaveBeenLastCalledWith("send_raw", expect.objectContaining({
    connectionId: 41, linkRevision: 8, command: "ATI",
  }));
});
