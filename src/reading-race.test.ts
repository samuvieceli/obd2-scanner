import { afterEach, expect, it, vi } from "vitest";
import { api } from "./api";
import { state } from "./store";
import { markDisconnected } from "./views/connection";
import { startPolling } from "./views/dashboard";

vi.mock("./ui", async (original) => ({ ...await original<typeof import("./ui")>(), toast: vi.fn() }));
vi.mock("./views/link-optimization", () => ({ carIdentified: vi.fn() }));

afterEach(() => vi.restoreAllMocks());

it("does not turn reading on after the link was closed while the adapter answered", async () => {
  state.connection = "connected";
  state.connectionId = 7;
  state.polling = false;
  state.readingPaused = false;
  let release!: () => void;
  vi.spyOn(api, "setLive").mockImplementation(() => new Promise<void>((ok) => (release = ok)));
  const pending = startPolling(true);
  // The connection is lost (or the user disconnects) before set_live answers.
  state.connectionId = 8;
  markDisconnected();
  release();
  await pending;
  expect(state.polling).toBe(false);
  expect(state.readingPaused).toBe(false);
});

it("turns reading on and off normally", async () => {
  state.connection = "connected";
  state.connectionId = 9;
  vi.spyOn(api, "setLive").mockResolvedValue(undefined);
  await startPolling(true);
  expect(state.polling).toBe(true);
  await startPolling(false);
  expect(state.polling).toBe(false);
  expect(state.readingPaused).toBe(true);
});
