import { describe, expect, it } from "vitest";
import { buildBackup, parseBackup, planRestore, type BackupFile } from "./backup";
import { cleanCheck, cleanDrive, cleanPerfResult, emptyHistory, type BackupHistory } from "./backup-history";
import { MAX_DRIVES, type StoredDrive } from "./drives";
import { MAX_PERF_RESULTS, PERF_TESTS, type PerfResult } from "./perf";
import { newProfile, parsePrefs, type Prefs } from "./prefs";
import type { SavedCheck } from "./prepurchase";

const VIN_A = "9BWAB45UXRT000123";
const VIN_B = "9BGKS48U0FG123456";

const car = (id: string, name: string, vin: string | null = null) => ({ ...newProfile(name, id), vin });
const prefsWith = (...profiles: ReturnType<typeof car>[]): Prefs =>
  parsePrefs({ profiles, activeProfile: profiles[0].id, linkProfiles: [], linkLibrary: [] });

const perf = (at: number, profileId?: string, test: PerfResult["test"] = "0-100"): PerfResult =>
  ({ test, timeS: 9.8, distanceM: 140, avgG: 0.29, sampleHz: 6, at, ...(profileId ? { profileId } : {}) });

const drive = (endedAt: number, profileId: string): StoredDrive => ({
  profileId, fuel: "auto", ethanolPercent: 27, cost: 12.5, endedAt, runningS: 900, movingS: 800, idleS: 100,
  distanceKm: 10, fuelL: 1, fuelKm: 10, fuelTimeS: 900, maxSpeed: 80, alerts: ["coolant"], reason: "engine_off",
});

const check = (id: string, at: number): SavedCheck => ({
  id, at, name: "Onix prata do anúncio", vin: VIN_B, dashKm: 52000, light: "warn",
  items: [
    { id: "vin_match", section: "identity", light: "bad", text: "bad", values: { doc: VIN_B, ecu: VIN_A } },
    { id: "unit_vins", section: "identity", light: "warn", text: "warn", values: { n: 1, total: 3 }, codes: [`7E1: ${VIN_A}`] },
    { id: "idle_findings", section: "engine", light: "warn", text: "warn", values: {}, findings: [{ id: "lean", severity: "warning", values: { trim: 12 }, causes: ["vacuum_leak"] }] },
  ],
  dtcText: { P0171: "Mistura pobre" },
});

const history = (h: Partial<BackupHistory>): BackupHistory => ({ ...emptyHistory(), ...h });

const make = (prefs: Prefs, h: BackupHistory, anonymous = false) =>
  buildBackup({ prefs, storage: {}, journeys: [], history: h, appVersion: "0.9.0", anonymous, carName: (n) => `Carro ${n}`, now: new Date("2026-12-02T12:00:00Z") });

function reread(b: unknown) {
  const r = parseBackup(JSON.stringify(b));
  if ("error" in r) throw new Error(r.error);
  return r;
}

const current = (prefs: Prefs, h: BackupHistory = emptyHistory()) => ({
  prefs, journeyOwners: new Map<string, string>(), storageKeys: new Set<string>(), history: h,
});

describe("results in the backup file", () => {
  it("round-trips performance results, pre-purchase checks and drive history", () => {
    const h = history({ perfResults: [perf(1, "a"), perf(2)], prepurchaseChecks: [check("c1", 5)], drives: [drive(10, "a")] });
    const { backup, skippedResults } = reread(make(prefsWith(car("a", "Onix")), h));
    expect(skippedResults).toBe(0);
    expect(backup.perfResults).toEqual(h.perfResults);
    expect(backup.prepurchaseChecks).toEqual(h.prepurchaseChecks);
    expect(backup.drives).toEqual(h.drives);
  });

  it("opens a copy made before results were included, with empty lists", () => {
    const old = JSON.parse(JSON.stringify(make(prefsWith(car("a", "Onix")), emptyHistory())));
    delete old.perfResults;
    delete old.prepurchaseChecks;
    delete old.drives;
    const { backup, skippedResults } = reread(old);
    expect(skippedResults).toBe(0);
    expect([backup.perfResults, backup.prepurchaseChecks, backup.drives]).toEqual([[], [], []]);
    const plan = planRestore(backup, "merge", current(prefsWith(car("x", "Meu")), history({ drives: [drive(1, "x")] })));
    expect(plan.history.drives).toEqual([drive(1, "x")]);
  });

  it("drops damaged entries one by one and rebuilds the good ones without unknown fields", () => {
    const file = JSON.parse(JSON.stringify(make(prefsWith(car("a", "Onix")), history({
      perfResults: [perf(1, "a"), perf(2, "a")], prepurchaseChecks: [check("c1", 1), check("c2", 2)], drives: [drive(1, "a"), drive(2, "a")],
    }))));
    file.perfResults[1].test = "0-300";
    file.perfResults[0].extra = "lixo";
    file.prepurchaseChecks[1].items[0].section = "motor";
    file.prepurchaseChecks[0].items[2].findings[0].values.trim = "12";
    file.drives[1].alerts = "coolant";
    file.drives[0].maxSpeed = "rápido";
    const { backup, skippedResults } = reread(file);
    expect(skippedResults).toBe(4);
    expect(backup.perfResults).toEqual([perf(1, "a")]);
    expect(backup.prepurchaseChecks).toEqual([]);
    expect(backup.drives).toHaveLength(1);
    expect(backup.drives[0]).not.toHaveProperty("maxSpeed");
    expect(reread({ ...file, drives: "x" }).skippedResults).toBe(4 - 1 + 1);
  });

  it("fills fields older versions did not save instead of breaking the screens", () => {
    expect(cleanPerfResult({ test: "40-80", timeS: 5, at: 1 })).toEqual({ test: "40-80", timeS: 5, at: 1, distanceM: 0, avgG: 0, sampleHz: 0 });
    expect(cleanDrive({ profileId: "a", fuel: "auto", endedAt: 1, runningS: 1, distanceKm: 1, fuelL: 0, alerts: [] }))
      .toMatchObject({ movingS: 0, idleS: 0, reason: "disconnected" });
    expect(cleanCheck({ id: "c", at: 1, name: "", light: "purple", items: [] })).toBeUndefined();
  });

  it("removes listing names and every chassis number read when made to be shared", () => {
    const h = history({ perfResults: [perf(1, "a")], prepurchaseChecks: [check("c1", 5)], drives: [drive(10, "a")] });
    const text = JSON.stringify(make(prefsWith(car("a", "Onix", VIN_A)), h, true));
    expect(text).not.toContain(VIN_A);
    expect(text).not.toContain(VIN_B);
    expect(text).not.toContain("Onix prata");
    const { backup } = reread(JSON.parse(text));
    expect(backup.prepurchaseChecks[0]).toMatchObject({ name: "", light: "warn", dashKm: 52000 });
    expect(backup.prepurchaseChecks[0]).not.toHaveProperty("vin");
    expect(backup.perfResults).toEqual(h.perfResults);
    expect(backup.drives).toEqual(h.drives);
  });
});

describe("restoring results", () => {
  it("moves results to the local car with the same chassis number and keeps what is here", () => {
    const file = reread(make(prefsWith(car("a", "Onix", VIN_A), car("b", "Gol")), history({
      perfResults: [perf(5, "a"), perf(6, "b")], drives: [drive(5, "a")], prepurchaseChecks: [check("c1", 5)],
    }))).backup;
    const mine = history({ perfResults: [perf(1, "x")], drives: [drive(1, "x")], prepurchaseChecks: [check("c0", 1)] });
    const plan = planRestore(file, "merge", current(prefsWith(car("x", "Meu", VIN_A)), mine));
    expect(plan.history.perfResults.map((r) => [r.at, r.profileId])).toEqual([[1, "x"], [5, "x"], [6, "b"]]);
    expect(plan.history.drives.map((d) => [d.endedAt, d.profileId])).toEqual([[1, "x"], [5, "x"]]);
    expect(plan.history.prepurchaseChecks.map((c) => c.id)).toEqual(["c0", "c1"]);
  });

  it("counts results that have no confirmed owner instead of attributing them to the first car", () => {
    const file = reread(make(prefsWith(car("default", "Outro", VIN_B)), history({
      perfResults: [perf(5)], drives: [drive(1, "missing")], prepurchaseChecks: [{ ...check("c1", 1), vin: undefined }],
    }))).backup;
    const plan = planRestore(file, "merge", current(prefsWith(car("default", "Meu", VIN_A))));
    const added = plan.prefs.profiles.find((p) => p.vin === VIN_B);
    expect(added?.id).not.toBe("default");
    expect(plan.history).toEqual(emptyHistory());
    expect(plan.orphans).toBe(3);
  });

  it("replace never deletes or changes results and keeps the cars they belong to", () => {
    const file = reread(make(prefsWith(car("a", "Onix")), history({ drives: [drive(1, "x"), drive(2, "a")], prepurchaseChecks: [{ ...check("c0", 1), name: "Outro nome" }] }))).backup;
    const mine = history({ drives: [{ ...drive(1, "x"), distanceKm: 99 }], prepurchaseChecks: [check("c0", 1)] });
    const plan = planRestore(file, "replace", current(prefsWith(car("x", "Meu")), mine));
    expect(plan.prefs.profiles.map((p) => p.id)).toEqual(["x", "a"]);
    expect(plan.history.drives.map((d) => [d.endedAt, d.distanceKm])).toEqual([[1, 99], [2, 10]]);
    expect(plan.history.prepurchaseChecks).toEqual([check("c0", 1)]);
  });

  it("keeps each list's usual limit, the newest entries staying", () => {
    const file = reread(make(prefsWith(car("a", "Onix")), history({ drives: Array.from({ length: 60 }, (_, i) => drive(1000 + i, "a")) }))).backup;
    const mine = history({ drives: Array.from({ length: 60 }, (_, i) => drive(i, "a")) });
    const plan = planRestore(file, "merge", current(prefsWith(car("a", "Onix")), mine));
    expect(plan.history.drives).toHaveLength(MAX_DRIVES);
    expect(plan.history.drives[0].endedAt).toBe(20);
    expect(plan.history.drives.at(-1)?.endedAt).toBe(1059);
  });
});

// ---------------------------------------------------------------------------
// Random restores: many files and computers, some entries damaged on purpose.

function rng(seed: number) {
  return () => {
    seed = (seed * 1103515245 + 12345) % 2 ** 31;
    return seed / 2 ** 31;
  };
}

describe("random restores", () => {
  it("never fails, never loses what is here, never links results to a missing car and is idempotent", () => {
    const r = rng(42);
    const pick = <T>(xs: readonly T[]) => xs[Math.floor(r() * xs.length)];
    const ids = ["default", "a", "b", "c"];
    const vins = [null, VIN_A, VIN_B];
    const randomCars = () => {
      const chosen = ids.filter(() => r() < 0.6);
      // A chassis number names one car: never two profiles with the same one.
      const free = [...vins];
      return (chosen.length ? chosen : ["default"]).map((id) => {
        const vin = pick(free);
        if (vin) free.splice(free.indexOf(vin), 1);
        return car(id, `Carro ${id}`, vin);
      });
    };
    const randomHistory = (profiles: string[]): BackupHistory => ({
      perfResults: Array.from({ length: Math.floor(r() * 8) }, () => perf(Math.floor(r() * 50), r() < 0.2 ? undefined : pick(profiles), pick(PERF_TESTS).id)),
      prepurchaseChecks: Array.from({ length: Math.floor(r() * 4) }, () => check(`c${Math.floor(r() * 6)}`, Math.floor(r() * 50))),
      drives: Array.from({ length: Math.floor(r() * 8) }, () => drive(Math.floor(r() * 50), pick(profiles))),
    });
    const damage = (file: Record<string, unknown[]>) => {
      for (const key of ["perfResults", "prepurchaseChecks", "drives"]) {
        if (r() < 0.2 && file[key].length) file[key][0] = pick([null, "x", 7, {}, { ...(file[key][0] as object), at: "ontem", endedAt: null }]);
      }
    };

    for (let round = 0; round < 1500; round++) {
      const theirCars = randomCars();
      const built: BackupFile = make(prefsWith(...theirCars), randomHistory(theirCars.map((c) => c.id)), r() < 0.3);
      const raw = JSON.parse(JSON.stringify(built));
      damage(raw);
      const { backup } = reread(raw);
      const myCars = randomCars();
      const mine = randomHistory(myCars.map((c) => c.id));
      const mode = r() < 0.5 ? "merge" : "replace";
      const plan = planRestore(backup, mode, current(prefsWith(...myCars), mine));

      const cars = new Set(plan.prefs.profiles.map((p) => p.id));
      // Results that came from the file always belong to a car that exists here.
      const fromFile = <T>(list: T[], here: T[]) => list.filter((x) => !here.some((y) => JSON.stringify(y) === JSON.stringify(x)));
      for (const x of fromFile(plan.history.perfResults, mine.perfResults)) expect(cars.has(x.profileId ?? "default")).toBe(true);
      for (const d of fromFile(plan.history.drives, mine.drives)) expect(cars.has(d.profileId)).toBe(true);
      // Everything that was here is still here, unchanged (lists stay far below their limits).
      for (const x of mine.perfResults) expect(plan.history.perfResults).toContainEqual(x);
      for (const x of mine.prepurchaseChecks) expect(plan.history.prepurchaseChecks).toContainEqual(x);
      for (const x of mine.drives) expect(plan.history.drives).toContainEqual(x);
      expect(plan.history.perfResults.length).toBeLessThanOrEqual(MAX_PERF_RESULTS);
      // Every saved entry is one the screens accept as it is.
      for (const x of plan.history.perfResults) expect(cleanPerfResult(x)).toEqual(x);
      for (const x of plan.history.prepurchaseChecks) expect(cleanCheck(x)).toEqual(x);
      for (const x of plan.history.drives) expect(cleanDrive(x)).toEqual(x);
      // Restoring the same file again adds nothing.
      const again = planRestore(backup, mode, current(plan.prefs, plan.history));
      expect(again.history).toEqual(plan.history);
    }
  });
});
