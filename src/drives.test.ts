import { afterEach, describe, expect, it, vi } from "vitest";
import { loadDrives, addDrive, clearDrives, compareByFuel, removeDrive, driveCoverage, fuelGroup, monthlyTotals, storedDrive, usualKmPerL, type StoredDrive } from "./drives";

function drive(fuel: StoredDrive["fuel"], km: number, l: number, extra: Partial<StoredDrive> = {}): StoredDrive {
  return {
    endedAt: 0,
    runningS: 1000,
    movingS: 800,
    idleS: 200,
    distanceKm: km,
    fuelL: l,
    alerts: [],
    reason: "engine_off",
    profileId: "default",
    fuel,
    ...extra,
  };
}

describe("trip history", () => {
  it("ignores negative totals and invalid optional readings while preserving valid history", () => {
    const good = drive("gasoline", 10, 1);
    const invalid = [
      { ...good, distanceKm: -1 }, { ...good, fuelL: -1 }, { ...good, runningS: -1 },
      { ...good, idleS: NaN }, { ...good, maxCoolant: Infinity }, { ...good, fuelKm: "unknown" },
    ];
    const raw = JSON.stringify([good, ...invalid]);
    expect(loadDrives({ getItem: () => raw })).toEqual([good]);
    expect(fuelGroup({ ...good, fuel: "constructor" as StoredDrive["fuel"] })).toBe("other");
  });

  it("keeps currencies separate and does not guess the currency of old automatic drives", () => {
    const [month] = monthlyTotals([
      drive("gasoline", 10, 1, { cost: 6 }),
      drive("auto", 10, 1, { cost: 2, fuelRegion: "us" }),
      drive("auto", 10, 1, { cost: 3 }),
      drive("us_regular", 10, 1, { cost: 1 }),
    ]);
    expect([...month.costs]).toEqual([["br", 6], ["us", 3]]);
    expect(month.noCost).toBe(1);
    expect(month.distanceKm).toBe(40);
  });

  it("groups flex drives by the ethanol the car reported", () => {
    expect(fuelGroup(drive("auto", 10, 1, { ethanolPercent: 30 }))).toBe("gasoline");
    expect(fuelGroup(drive("auto", 10, 1, { ethanolPercent: 95 }))).toBe("ethanol");
    expect(fuelGroup(drive("auto", 10, 1, { ethanolPercent: 55 }))).toBe("mixed");
    expect(fuelGroup(drive("auto", 10, 1))).toBe("other");
    expect(fuelGroup(drive("gasoline_premium", 10, 1))).toBe("gasoline");
    expect(fuelGroup(drive("diesel", 10, 1))).toBe("other");
    expect(fuelGroup(drive("us_e15", 10, 1))).toBe("gasoline");
    expect(fuelGroup(drive("eu_e85", 10, 1))).toBe("ethanol");
    expect(fuelGroup(drive("eu_lpg", 10, 1))).toBe("other");
  });

  it("averages by distance over fuel, long drives weighing more", () => {
    const stats = compareByFuel([
      drive("gasoline", 100, 8),
      drive("gasoline", 10, 2, { maxCoolant: 104 }),
      drive("ethanol", 50, 6, { idleS: 500 }),
    ]);
    expect(stats.map((s) => s.group)).toEqual(["gasoline", "ethanol"]);
    expect(stats[0].kmPerL).toBeCloseTo(11, 5);
    expect(stats[0].maxCoolant).toBe(104);
    expect(stats[1].kmPerL).toBeCloseTo(50 / 6, 5);
    expect(stats[1].idleShare).toBe(0.5);
  });

  it("gives no average for tiny drives", () => {
    expect(compareByFuel([drive("ethanol", 0.5, 0.01)])[0].kmPerL).toBeUndefined();
  });

  it("aggregates paired fuel and distance without including drives recorded with the computer off", () => {
    const drives = [drive("gasoline", 10, 0.5, { fuelKm: 5, economyFuelL: 0.5 }), drive("gasoline", 20, 0, { fuelKm: 0, economyFuelL: 0 })];
    expect(compareByFuel(drives)[0]).toMatchObject({ distanceKm: 30, fuelKm: 5, kmPerL: 10 });
    expect(monthlyTotals(drives)[0].kmPerL).toBe(10);
  });

  it("adds up each month, newest first, with the cost of the drives that have one", () => {
    const nov = new Date(2026, 10, 20).getTime();
    const oct = new Date(2026, 9, 5).getTime();
    const months = monthlyTotals([
      drive("gasoline", 10, 1, { endedAt: oct, cost: 6.3 }),
      drive("gasoline", 30, 2, { endedAt: nov, cost: 12.6 }),
      drive("gasoline", 20, 1, { endedAt: nov }),
    ]);
    expect(months.map((m) => m.month)).toEqual(["2026-11", "2026-10"]);
    expect(months[0]).toMatchObject({ drives: 2, distanceKm: 50, fuelL: 3, noCost: 1 });
    expect(months[0].costs.get("br")).toBeCloseTo(12.6);
    expect(months[0].kmPerL).toBeCloseTo(50 / 3);
    expect(months[1].costs.get("br")).toBeCloseTo(6.3);
  });

  it("knows the usual economy only with enough history", () => {
    const few = [drive("gasoline", 10, 1), drive("gasoline", 10, 1)];
    expect(usualKmPerL(few, "gasoline")).toBeUndefined();
    const enough = [...few, drive("gasoline", 20, 1)];
    expect(usualKmPerL(enough, "gasoline")).toBeCloseTo(40 / 3);
    expect(usualKmPerL(enough, "ethanol")).toBeUndefined();
  });
});

describe("partly read fuel in the history", () => {
  const at = (day: number) => new Date(2026, 10, day).getTime();

  it("marks the month when a drive had the fuel flow read only in part", () => {
    const whole = drive("gasoline", 10, 1, { endedAt: at(1), fuelTimeS: 1000 });
    const partial = drive("gasoline", 10, 0.4, { endedAt: at(2), fuelTimeS: 400 });
    const [month] = monthlyTotals([whole, partial]);
    expect(month.partialFuel).toBe(1);
    expect(driveCoverage(whole)).toBe("complete");
    expect(driveCoverage(partial)).toBe("partial");
  });

  it("does not mark old drives that kept no reading time, nor whole ones", () => {
    const old = drive("gasoline", 10, 1, { endedAt: at(1) });
    expect(driveCoverage(old)).toBe("unknown");
    expect(monthlyTotals([old, drive("gasoline", 5, 0.5, { endedAt: at(2), fuelTimeS: 1000 })])[0].partialFuel).toBe(0);
  });

  it("leaves the litres of an almost-unread drive out of the month, like the drive screen does", () => {
    const whole = drive("gasoline", 10, 1, { endedAt: at(1), fuelTimeS: 1000 });
    const none = drive("gasoline", 10, 0.2, { endedAt: at(2), fuelTimeS: 100 });
    expect(driveCoverage(none)).toBe("none");
    const [month] = monthlyTotals([whole, none]);
    expect(month.fuelL).toBeCloseTo(1, 6);
    expect(month.partialFuel).toBe(1);
    const [only] = monthlyTotals([none]);
    expect(only.hasFuel).toBe(false);
    expect(only.partialFuel).toBe(1);
  });
});

describe("drive origin", () => {
  const summary = { endedAt: 1, runningS: 600, movingS: 500, idleS: 100, distanceKm: 5, fuelL: 0.5, fuelTimeS: 600, alerts: [], reason: "disconnected" as const };
  const prices = { gasoline: 6, ethanol: 4 };

  it("keeps the profile and fuel the drive started with, even if the profile changed", () => {
    const d = storedDrive(summary, { profileId: "car-a", fuel: "diesel" }, 90, "car-b", prices, "br");
    expect(d.profileId).toBe("car-a");
    expect(d.fuelRegion).toBe("br");
    expect(d.fuel).toBe("diesel");
  });

  it("does not take the ethanol share of another car's sensor", () => {
    expect(storedDrive(summary, { profileId: "car-a", fuel: "auto" }, 90, "car-b", prices, "br").ethanolPercent).toBeUndefined();
    expect(storedDrive(summary, { profileId: "car-a", fuel: "auto" }, 90, "car-a", prices, "br").ethanolPercent).toBe(90);
    expect(storedDrive(summary, { profileId: "car-a", fuel: "auto", ethanolPercent: 30 }, 90, "car-b", prices, "br").ethanolPercent).toBe(30);
  });
});

describe("saving the trip history", () => {
  const drive = (profileId: string, endedAt: number) => ({ profileId, endedAt, runningS: 60, distanceKm: 1, fuelL: 0.1, alerts: [] }) as unknown as StoredDrive;
  const stub = (text: string | null, failRead = false) => {
    const data = new Map<string, string>();
    if (text !== null) data.set("driveHistory", text);
    vi.stubGlobal("localStorage", {
      getItem: (k: string) => { if (failRead) throw new Error("blocked"); return data.get(k) ?? null; },
      setItem: (k: string, v: string) => void data.set(k, v),
      removeItem: (k: string) => void data.delete(k),
    });
    return data;
  };
  afterEach(() => vi.unstubAllGlobals());

  it("does not replace a list it could not read when adding, removing or clearing", () => {
    for (const failRead of [false, true]) {
      const text = failRead ? JSON.stringify([drive("b", 1)]) : "[{";
      const data = stub(text, failRead);
      expect(addDrive(drive("a", 2))).toBe(false);
      expect(removeDrive("b", 1)).toBe(false);
      expect(clearDrives("b")).toBe(false);
      expect(data.get("driveHistory")).toBe(text);
    }
  });

  it("changes only the chosen car's entries", () => {
    const data = stub(JSON.stringify([drive("a", 1), drive("b", 2)]));
    expect(addDrive(drive("a", 3))).toBe(true);
    expect(removeDrive("a", 1)).toBe(true);
    expect(clearDrives("a")).toBe(true);
    expect(JSON.parse(data.get("driveHistory")!)).toEqual([drive("b", 2)]);
  });
});
