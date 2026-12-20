import { afterEach, expect, it, vi } from "vitest";

afterEach(() => vi.unstubAllGlobals());

it("refuses a gap or overlap between batches instead of shifting breaks and fuel sources", async () => {
  vi.resetModules();
  const batches = [
    { from: 0, rows: [[0, 1]], breaks: [], fuelSources: ["maf"] },
    { from: 1, rows: [[2, 3]], breaks: [1], fuelSources: ["pid"] },
  ];
  const transaction = () => {
    const tx = {
      objectStore: () => ({ get: () => ({ result: { keys: [] } }), getAll: () => ({ result: batches }) }),
      oncomplete: () => {},
    };
    queueMicrotask(() => tx.oncomplete());
    return tx;
  };
  vi.stubGlobal("IDBKeyRange", { bound: () => "trip range" });
  vi.stubGlobal("indexedDB", {
    open: () => {
      const request = { result: { transaction }, onsuccess: () => {} };
      queueMicrotask(() => request.onsuccess());
      return request;
    },
  });
  const { loadLog } = await import("./journey-store");
  const read = () => loadLog("trip", { strict: true });
  await expect(read()).resolves.toEqual({ keys: [], rows: [[0, 1], [2, 3]], breaks: [1], fuelSources: ["maf", "pid"] });
  for (const offset of [2, 0]) {
    batches[1].from = offset;
    await expect(read()).resolves.toBeNull();
  }
});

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

// Enter the callback of the last IndexedDB read with a fixed inventory.
async function transactionFor(entries: object[], cloneFailure = false) {
  vi.resetModules();
  const put = vi.fn();
  const add = vi.fn(() => { if (cloneFailure) throw new DOMException("cannot clone", "DataCloneError"); });
  const remove = vi.fn();
  const abort = vi.fn();
  const transaction = () => {
    const previous = { result: entries.length ? { keys: [] } : undefined, onsuccess: () => {} };
    const tx = {
      abort,
      objectStore: (name: string) => name === "journeys"
        ? { getAll: () => ({ result: entries }), put, delete: remove }
        : { get: () => previous, add, put, delete: remove },
      oncomplete: () => {}, onabort: () => {},
    };
    queueMicrotask(() => {
      previous.onsuccess();
      if (abort.mock.calls.length) tx.onabort();
      else tx.oncomplete();
    });
    return tx;
  };
  vi.stubGlobal("IDBKeyRange", { bound: () => "range" });
  vi.stubGlobal("indexedDB", {
    open: () => {
      const request = { result: { transaction }, onsuccess: () => {} };
      queueMicrotask(() => request.onsuccess());
      return request;
    },
  });
  return { ...await import("./journey-store"), put, add, abort, remove };
}

const base = {
  id: "trip", profileId: "car", name: "", note: "", startedAt: Date.now(), fuel: "auto", source: "live",
  method: null, calibrated: false, distanceKm: 0, runningS: 0,
} as const;

it("rolls back the list entry if queuing the log fails synchronously", async () => {
  const { saveJourney, put, abort } = await transactionFor([], true);
  expect(await saveJourney(base, { keys: [], rows: [] })).toBe(false);
  expect(put).toHaveBeenCalledWith({ ...base, revision: 1 });
  expect(abort).toHaveBeenCalledOnce();
});

it("refuses a second active trip and stale or foreign metadata", async () => {
  const open = { ...base, active: true, revision: 2 };
  const { saveJourneyBatch, saveJourney, put } = await transactionFor([open, { ...base, id: "closed", revision: 3 }]);
  const log = { keys: [], rows: [] };
  expect(await saveJourneyBatch({ ...base, id: "other", active: true }, log, 0, 0)).toBe("conflict");
  expect(await saveJourneyBatch({ ...open, profileId: "other" }, log, 0, 0)).toBe("conflict");
  expect(await saveJourney({ ...base, id: "closed", revision: 2 })).toBe(false);
  expect(await saveJourney({ ...base, id: "closed", revision: 3, profileId: "other" })).toBe(false);
  expect(await saveJourney({ ...base, id: "closed", revision: 3 }, undefined, () => false)).toBe(false);
  expect(put).not.toHaveBeenCalled();
});

it.each([[29, 1, "saved"], [30, 1, "expired"], [31, 1, "expired"], [30, 0, "expired"], [30, -1, "saved"]] as const)(
  "returns the retention outcome for %i entries at offset %i without losing the final batch", async (count, delta, outcome) => {
    const endedAt = Date.now();
    const entries = Array.from({ length: count }, (_, i) => ({ ...base, id: String(i), endedAt: endedAt + delta * (i + 1) }));
    const { saveJourneyBatch, put, add, remove } = await transactionFor([...entries, { ...base, active: true }]);
    const log = { keys: [], rows: Array.from({ length: 65 }, (_, i) => [i, 1]) };
    expect(await saveJourneyBatch({ ...base, endedAt }, log, 32, 65)).toBe(outcome);
    expect(add).toHaveBeenCalledWith(expect.objectContaining({ rows: log.rows.slice(32) }));
    expect(remove).not.toHaveBeenCalledWith(base.id);
    expect(!!put.mock.calls[0][0].recovery).toBe(outcome === "expired");
  },
);

it("checks ownership again in the transaction before repairing missing samples", async () => {
  vi.resetModules();
  const add = vi.fn();
  let saved = { profileId: "other", active: false };
  const transaction = vi.fn(() => {
    const meta = { result: saved };
    const log = { result: undefined, onsuccess: () => {} };
    const tx = {
      objectStore: (name: string) => name === "journeys" ? { get: () => meta } : { get: () => log, add },
      oncomplete: () => {},
    };
    queueMicrotask(() => {
      log.onsuccess();
      tx.oncomplete();
    });
    return tx;
  });
  vi.stubGlobal("indexedDB", {
    open: () => {
      const request = { result: { transaction }, onsuccess: () => {} };
      queueMicrotask(() => request.onsuccess());
      return request;
    },
  });
  const { restoreMissingLog } = await import("./journey-store");
  const log = { keys: ["rpm"], rows: [[0, 1.2, 800]] };
  await expect(restoreMissingLog("trip", "car", log)).resolves.toBe(false);
  expect(add).not.toHaveBeenCalled();
  saved = { profileId: "car", active: false };
  await expect(restoreMissingLog("trip", "car", log)).resolves.toBe(true);
  expect(add).toHaveBeenCalledExactlyOnceWith({ id: "trip", log });
});

it("prunes finished journeys older than 30 days or past 30 newest while sparing active ones", async () => {
  vi.resetModules();
  const { expiredJourneyIds, JOURNEY_RETENTION_MAX_AGE_MS, JOURNEY_RETENTION_MAX_COUNT } = await import("./journey-store");
  const now = 2_000_000_000_000;
  const base = { profileId: "car", name: "", note: "", fuel: "auto" as const, source: "live" as const, method: null, calibrated: false, distanceKm: 10, runningS: 600 };
  const entries = [
    { ...base, id: "active-old", startedAt: now - JOURNEY_RETENTION_MAX_AGE_MS * 3, endedAt: undefined, active: true },
    ...Array.from({ length: JOURNEY_RETENTION_MAX_COUNT + 2 }, (_, i) => ({
      ...base,
      id: `done-${i}`,
      startedAt: now - (i + 1) * 60_000,
      endedAt: now - (i + 1) * 60_000,
      active: false,
    })),
    { ...base, id: "expired-age", startedAt: now - JOURNEY_RETENTION_MAX_AGE_MS - 10_000, endedAt: now - JOURNEY_RETENTION_MAX_AGE_MS - 1_000, active: false },
  ];
  const drop = expiredJourneyIds(entries, now);
  expect(drop).not.toContain("active-old");
  expect(drop).toContain(`done-${JOURNEY_RETENTION_MAX_COUNT}`);
  expect(drop).toContain(`done-${JOURNEY_RETENTION_MAX_COUNT + 1}`);
  expect(drop).toContain("expired-age");
  expect(drop).toHaveLength(3);
});

it("applies the exact age boundary to the end of the trip across profiles", async () => {
  const { expiredJourneyIds, JOURNEY_RETENTION_MAX_AGE_MS: age } = await import("./journey-store");
  const now = 2_000_000_000_000;
  const entries = [29, 30, 31].map(days => ({
    id: String(days), profileId: "car" + days, name: "", note: "", fuel: "auto" as const,
    source: "recording" as const, method: null, calibrated: false, distanceKm: 1, runningS: 60,
    startedAt: now - age * 2, endedAt: now - days * 86400000,
  }));
  expect(expiredJourneyIds(entries, now)).toEqual(["31"]);
});
