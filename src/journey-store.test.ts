import { afterEach, expect, it, vi } from "vitest";

afterEach(() => vi.unstubAllGlobals());

it("reports an aborted deletion and retries both stores in one transaction", async () => {
  vi.resetModules();
  const deleteEntry = vi.fn();
  const deleteLog = vi.fn();
  const deleteBatches = vi.fn();
  const bound = vi.fn(() => "trip range");
  let abort = true;
  const transaction = vi.fn(() => {
    const tx = {
      objectStore: (name: string) => ({ delete: name === "journeys" ? deleteEntry : name === "journeyLogs" ? deleteLog : deleteBatches }),
      onabort: () => {},
      oncomplete: () => {},
      error: new Error("blocked"),
    };
    queueMicrotask(() => abort ? tx.onabort() : tx.oncomplete());
    return tx;
  });
  vi.stubGlobal("IDBKeyRange", { bound });
  vi.stubGlobal("indexedDB", {
    open: () => {
      const request = { result: { transaction }, onsuccess: () => {} };
      queueMicrotask(() => request.onsuccess());
      return request;
    },
  });
  const { deleteJourney } = await import("./journey-store");

  await expect(deleteJourney("trip-1")).resolves.toBe(false);
  abort = false;
  await expect(deleteJourney("trip-1")).resolves.toBe(true);
  expect(transaction).toHaveBeenCalledWith(["journeys", "journeyLogs", "journeyBatches"], "readwrite");
  expect(deleteEntry.mock.calls).toEqual([["trip-1"], ["trip-1"]]);
  expect(deleteLog.mock.calls).toEqual([["trip-1"], ["trip-1"]]);
  expect(deleteBatches.mock.calls).toEqual([["trip range"], ["trip range"]]);
});
