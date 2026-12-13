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

it("rolls back the list entry if queuing the log fails synchronously", async () => {
  vi.resetModules();
  const abort = vi.fn();
  const put = vi.fn();
  const transaction = () => ({
    abort,
    objectStore: (name: string) => name === "journeys" ? { put } : {
      put: () => { throw new DOMException("cannot clone", "DataCloneError"); },
    },
  });
  vi.stubGlobal("indexedDB", {
    open: () => {
      const request = { result: { transaction }, onsuccess: () => {} };
      queueMicrotask(() => request.onsuccess());
      return request;
    },
  });
  const { saveJourney } = await import("./journey-store");
  const meta = {
    id: "trip", profileId: "car", name: "", note: "", startedAt: 1, fuel: "auto", source: "live",
    method: null, calibrated: false, distanceKm: 0, runningS: 0,
  } as const;
  expect(await saveJourney(meta, { keys: [], rows: [] })).toBe(false);
  expect(put).toHaveBeenCalledWith(meta);
  expect(abort).toHaveBeenCalledOnce();
});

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
