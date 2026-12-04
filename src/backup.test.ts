import { describe, expect, it, vi } from "vitest";
import { BACKUP_FORMAT, backupStorage, buildBackup, parseBackup, planRestore, type BackupFile, type BackupJourney } from "./backup";
import { chosenProfile, linkChoiceFor, profileFromTest, withLinkChoice } from "./linkprofile";
import type { LinkTestReport } from "./api";
import { newProfile, parsePrefs, prefs, replacePrefs, type Prefs } from "./prefs";
import { initTrip, meters, refreshRestoredTripEntry } from "./trip";
import { loadMeters, saveMeters } from "./trips";

const VIN_A = "9BWAB45UXRT000123";

it("restores Standard for the matching car and adapter, including legacy backups", () => {
  const onix = car("source", "Onix", VIN_A);
  const gol = car("gol", "Gol");
  const mine = prefsWith(car("local", "Onix", VIN_A));
  const adapter = "ELM327 (COM3)";
  const rule = { shortGroups: true, responseCount: false };
  const report = { standard: { readingsPerS: 30 }, recommended: rule } as LinkTestReport;
  const onixLink = profileFromTest(report, adapter, onix, 1);
  const golLink = profileFromTest(report, adapter, gol, 2);
  const incoming = { ...prefsWith(onix, gol), linkProfiles: [onixLink, golLink] };
  const modern = make({ ...incoming, linkChoices: withLinkChoice([], onix.id, adapter, "standard") });
  const { linkChoices: _choices, ...legacy } = incoming;

  for (const [backup, otherChoice] of [
    [modern, "auto"],
    [{ ...modern, prefs: { ...legacy, linkChoice: "standard" } }, "standard"],
  ] as const) {
    const { prefs } = planRestore(backup, "replace", empty(mine));
    const choice = linkChoiceFor(prefs.linkChoices, "local", adapter);
    expect(choice).toBe("standard");
    expect(chosenProfile(prefs.linkProfiles, choice, "local", adapter)).toBeNull();
    expect(linkChoiceFor(prefs.linkChoices, "gol", adapter)).toBe(otherChoice);
    expect(linkChoiceFor(prefs.linkChoices, "local", "other adapter")).toBe("auto");
  }
  expect(make({ ...incoming, linkChoices: withLinkChoice([], onix.id, adapter, "standard") }, [], true).prefs)
    .toMatchObject({ linkProfiles: [], linkChoices: [] });
});

function prefsWith(...profiles: ReturnType<typeof newProfile>[]): Prefs {
  return parsePrefs({ profiles, activeProfile: profiles[0].id, linkProfiles: [], linkLibrary: [] });
}

function car(id: string, name: string, vin: string | null = null) {
  return { ...newProfile(name, id), vin };
}

function trip(id: string, profileId: string): BackupJourney {
  return {
    meta: { id, profileId, name: "Praia", note: "volta", startedAt: 1000, fuel: "auto", source: "live", method: null, calibrated: false, distanceKm: 12, runningS: 600 },
    log: { keys: ["rpm"], rows: [[0, 1.2, 800], [1, null, 900]] },
  };
}

function store(entries: Record<string, string>) {
  const keys = Object.keys(entries);
  return { length: keys.length, key: (i: number) => keys[i] ?? null, getItem: (k: string) => entries[k] ?? null };
}

const make = (prefs: Prefs, journeys: BackupJourney[] = [], anonymous = false) =>
  buildBackup({ prefs, storage: { "trips:a": JSON.stringify({ a: 1 }) }, journeys, appVersion: "0.9.0", anonymous, carName: (n) => `Carro ${n}`, now: new Date("2026-12-01T12:00:00Z") });

const reread = (b: BackupFile) => {
  const r = parseBackup(JSON.stringify(b));
  if ("error" in r) throw new Error(r.error);
  return r;
};

const empty = (prefs: Prefs) => ({ prefs, journeyOwners: new Map<string, string>(), storageKeys: new Set<string>() });

describe("backup file", () => {
  it("restores analysis pairs only to the matched profile and omits them from anonymous backups", () => {
    const source = prefsWith(car("source", "Onix", VIN_A));
    const item = {
      id: "053a6995-52e4-40ab-82bc-708095c36aa9", profileId: "source",
      startedAtUnixMs: 100, endedAtUnixMs: 200,
      compact: "# OBD2 Scanner · COMPACTO\nOnix", complete: "# OBD2 Scanner · COMPLETO\nOnix",
    };
    const input = { prefs: source, storage: {}, journeys: [], analyses: [item], appVersion: "test", carName: () => "Carro" };
    const { backup } = reread(buildBackup({ ...input, anonymous: false }));
    const current = empty(prefsWith(car("local", "Onix", VIN_A), car("source", "Outro", "9BWAB45UXRT000124")));
    expect(planRestore(backup, "merge", current).analyses).toEqual([{ ...item, profileId: "local" }]);
    expect(reread(buildBackup({ ...input, anonymous: true })).backup.analyses).toBeUndefined();
    const wrong = reread({ ...backup, analyses: [{ ...item, profileId: "unmapped" }] }).backup;
    expect(planRestore(wrong, "merge", current).analyses).toEqual([]);
  });

  it("round-trips settings, cars and trips", () => {
    const prefs = prefsWith(car("a", "Onix", VIN_A));
    const { backup, skipped } = reread(make(prefs, [trip("j1", "a")]));
    expect(skipped).toBe(0);
    expect(backup.format).toBe(BACKUP_FORMAT);
    expect(parsePrefs(backup.prefs).profiles[0].vin).toBe(VIN_A);
    expect(backup.journeys[0].log?.rows).toHaveLength(2);
  });

  it("can leave out chassis numbers and names to be shared", () => {
    const prefs = prefsWith({ ...car("a", "Onix da Ana", VIN_A), fingerprint: "private-ecu-fingerprint" });
    prefs.linkProfiles = [{ name: "Adaptador - Onix da Ana" }] as Prefs["linkProfiles"];
    const journey = trip("j1", "a");
    journey.meta.vehicleVin = VIN_A;
    const text = JSON.stringify(make(prefs, [journey], true));
    expect(text).not.toContain(VIN_A);
    expect(text).not.toContain("Onix da Ana");
    expect(text).not.toContain("Praia");
    expect(text).not.toContain("private-ecu-fingerprint");
    expect(parsePrefs((reread(make(prefs, [], true)).backup).prefs).profiles[0].name).toBe("Carro 1");
    expect(reread(make(prefs, [], true)).backup.prefs).toMatchObject({ linkProfiles: [] });
  });

  it("preserves trips with long notes accepted in the journey screen", () => {
    const long = trip("long", "a");
    long.meta.note = "a".repeat(2005);
    const restored = reread(make(prefsWith(car("a", "Carro")), [long]));
    expect(restored.skipped).toBe(0);
    expect(restored.backup.journeys).toEqual([long]);
  });

  it("refuses what is not a backup, a newer version, damaged text and wrong fields", () => {
    const good = JSON.parse(JSON.stringify(make(prefsWith(car("a", "Onix")))));
    expect(parseBackup("{not json")).toEqual({ error: "json" });
    expect(parseBackup(JSON.stringify({ ...good, format: "other" }))).toEqual({ error: "format" });
    expect(parseBackup(JSON.stringify({ ...good, version: 2 }))).toEqual({ error: "version" });
    expect(parseBackup(JSON.stringify({ ...good, journeys: "x" }))).toEqual({ error: "fields" });
    expect(parseBackup(JSON.stringify({ ...good, prefs: [] }))).toEqual({ error: "fields" });
  });

  it("drops damaged trips and unknown or invalid storage entries one by one", () => {
    const good = JSON.parse(JSON.stringify(make(prefsWith(car("a", "Onix")), [trip("j1", "a"), trip("j2", "a")])));
    good.journeys[1].log.rows = [["texto"]];
    good.journeys.push({ meta: { id: 3 }, log: null }, trip("j1", "a"));
    good.storage = { lang: "xx", theme: "dark", "trips:a": "[1]", "trips:": "{}", virus: "{}", "fill:a": '{"since":1}' };
    const r = parseBackup(JSON.stringify(good));
    if ("error" in r) throw new Error(r.error);
    expect(r.backup.journeys.map((j) => j.meta.id)).toEqual(["j1"]);
    expect(r.skipped).toBe(3);
    expect(Object.keys(r.backup.storage).sort()).toEqual(["fill:a", "theme"]);
  });

  it("only collects the entries that belong in a backup", () => {
    const entries = { prefs: "{}", lang: "pt-BR", "trips:a": '{"a":1}', connectionForm: '{"port":"COM3"}', theme: "dark", other: "1", chartKeys: "oops" };
    expect(Object.keys(backupStorage(store(entries))).sort()).toEqual(["lang", "theme", "trips:a"]);
  });
});

describe("restoring", () => {
  const file = (...journeys: BackupJourney[]) => reread(make(prefsWith(car("a", "Onix", VIN_A), car("b", "Gol")), journeys)).backup;

  it("merge adds missing cars and trips and keeps what is here", () => {
    const mine = prefsWith(car("x", "Meu carro", VIN_A));
    const plan = planRestore(file(trip("j1", "a"), trip("j2", "b")), "merge", { ...empty(mine), journeyOwners: new Map([["j2", "b"]]) });
    // "a" has the same chassis number as the car here: same car, not a copy.
    expect(plan.prefs.profiles.map((p) => p.id)).toEqual(["x", "b"]);
    expect(plan.cars).toBe(1);
    expect(plan.journeys.map((j) => [j.meta.id, j.meta.profileId])).toEqual([["j1", "x"]]);
    expect(plan.storage).toEqual({ "trips:x": '{"a":1}' });
  });

  it("leaves out a trip of a car missing from the file instead of giving it to another car", () => {
    const mine = prefsWith(car("default", "Carro daqui"));
    const plan = planRestore(file(trip("j1", "default")), "merge", empty(mine));
    expect(plan.journeys).toEqual([]);
    expect(plan.orphans).toBe(1);
  });

  it("does not let repaired duplicate IDs claim another car's items", () => {
    const mine = prefsWith(car("local", "Local"));
    const broken = { ...mine, profiles: [car("x", "Ambíguo"), car("x", "Também ambíguo"), car("x-1", "Onix", VIN_A)] };
    const backup = { ...make(broken, [trip("unknown", "x"), trip("known", "x-1")]), storage: {} };
    const plan = planRestore(backup, "merge", empty(mine));
    expect(plan.prefs.profiles.map(({ id, name, vin }) => ({ id, name, vin }))).toEqual([
      { id: "local", name: "Local", vin: null }, { id: "x-1", name: "Onix", vin: VIN_A },
    ]);
    expect(plan.journeys.map((j) => j.meta.id)).toEqual(["known"]);
    expect(plan.orphans).toBe(1);
  });

  it("never makes two profiles with one VIN and never erases a VIN here", () => {
    const mine = prefsWith(car("here", "Onix", VIN_A));
    const fromFile = { ...mine, profiles: [car("x", "Onix 1", VIN_A), car("y", "Onix 2", VIN_A)] };
    const twice = make(fromFile, [trip("j1", "y")]);
    const merged = planRestore(twice, "merge", empty(mine));
    expect(merged.prefs.profiles.filter((p) => p.vin === VIN_A).map((p) => p.id)).toEqual(["here"]);
    expect(merged.journeys[0].meta.profileId).toBe("here");
    // A copy without chassis numbers replacing this car keeps its VIN.
    const anonymous = make(prefsWith(car("here", "Sem nome", null)));
    const replaced = planRestore(anonymous, "replace", empty(mine));
    expect(replaced.prefs.profiles.find((p) => p.id === "here")?.vin).toBe(VIN_A);
  });

  it("replace keeps the cars here, even those without trips or results", () => {
    const mine = prefsWith(car("here", "Onix", VIN_A), car("other", "Compass", "9BWAB45UXRT000124"));
    const plan = planRestore(file(), "replace", empty(mine));
    expect(plan.prefs.profiles.map((p) => p.id)).toEqual(expect.arrayContaining(["here", "other"]));
  });

  it("merge never overwrites the meters of a car that has them", () => {
    const mine = prefsWith(car("a", "Onix"));
    const plan = planRestore(file(), "merge", { ...empty(mine), storageKeys: new Set(["trips:a"]) });
    expect(plan.storage).toEqual({});
  });

  it("fills an existing car's missing VIN in merge mode and keeps its settings", () => {
    const mine = prefsWith(car("a", "Nome local"));
    const plan = planRestore(file(trip("j1", "a")), "merge", empty(mine));
    expect(plan.prefs.profiles[0]).toMatchObject({ id: "a", name: "Nome local", vin: VIN_A });
    expect(plan.journeys[0].meta.profileId).toBe("a");
  });

  it("keeps different cars separate when their legacy IDs match", () => {
    const localVin = "9BWAB45UXRT000124";
    const mine = prefsWith(car("default", "Meu carro", localVin));
    const backup = make(prefsWith(car("default", "Outro carro", VIN_A)), [trip("j1", "default")]);
    const plan = planRestore(backup, "merge", empty(mine));
    const added = plan.prefs.profiles.find((p) => p.vin === VIN_A);
    expect(added?.id).not.toBe("default");
    expect(plan.journeys[0].meta.profileId).toBe(added?.id);
    expect(plan.prefs.profiles.find((p) => p.id === "default")?.vin).toBe(localVin);
    expect(planRestore(backup, "merge", empty(plan.prefs)).cars).toBe(0);
  });

  it("does not assume that the default ID of a different installation identifies the same car", () => {
    const mine = prefsWith(car("default", "Aqui"));
    const backup = make(prefsWith(car("default", "Outro", VIN_A)), [trip("j1", "default")]);
    const plan = planRestore(backup, "merge", empty(mine));
    expect(plan.prefs.profiles[0]).toEqual(mine.profiles[0]);
    expect(plan.prefs.profiles[1]).toMatchObject({ vin: VIN_A });
    expect(plan.journeys[0].meta.profileId).toBe(plan.prefs.profiles[1].id);
    expect(planRestore(backup, "merge", empty(plan.prefs)).cars).toBe(0);
  });

  it("never turns two cars of the file into one car here, and finds them again when restored twice", () => {
    // Here, "b" has the chassis number of the file's "a"; the file also has its own "b".
    const mine = prefsWith(car("b", "Meu carro", VIN_A));
    const backup = make(prefsWith(car("a", "Onix", VIN_A), car("b", "Gol")), [trip("j1", "a"), trip("j2", "b")]);
    for (const mode of ["merge", "replace"] as const) {
      const first = planRestore(backup, mode, empty(mine));
      const [a, b] = first.journeys.map((j) => j.meta.profileId);
      expect(a).toBe("b");
      expect(b).not.toBe("b");
      expect(first.prefs.profiles.find((p) => p.id === "b")?.vin).toBe(VIN_A);
      const again = planRestore(backup, mode, empty(first.prefs));
      expect(again.cars).toBe(mode === "merge" ? 0 : 2);
      expect(again.prefs.profiles.map((p) => p.id).sort()).toEqual(first.prefs.profiles.map((p) => p.id).sort());
    }
  });

  it("keeps a shared backup's anonymous default profile separate and reuses it when retried", () => {
    const mine = prefsWith(car("default", "Local", VIN_A));
    const shared = make(prefsWith(car("default", "Outro")), [trip("shared", "default")], true);
    const first = planRestore(shared, "merge", empty(mine));
    expect(first.prefs.profiles.map((p) => p.vin)).toEqual([VIN_A, null]);
    expect(first.journeys[0].meta.profileId).toBe(first.prefs.profiles[1].id);
    expect(first.journeys[0].meta.profileId).not.toBe("default");
    const again = planRestore(shared, "merge", empty(first.prefs));
    expect(again.cars).toBe(0);
  });

  it("keeps all cars and trips in an anonymous file separate from matching local IDs", () => {
    const mine = prefsWith(car("a", "Local", VIN_A), car("b", "Outro local"));
    const shared = reread(make(mine, [trip("shared", "a"), trip("other", "b")], true)).backup;
    const plan = planRestore(shared, "merge", { ...empty(mine), journeyOwners: new Map([["shared", "a"]]) });
    const added = plan.prefs.profiles.slice(2);
    expect(added.map((p) => p.vin)).toEqual([null, null]);
    expect(added.map((p) => p.id)).not.toEqual(["a", "b"]);
    expect(plan.journeys.map((j) => j.meta.profileId)).toEqual(added.map((p) => p.id));
    expect(plan.journeys.map((j) => j.meta.id)).not.toContain("shared");
    const journeyOwners = new Map(plan.journeys.map((j) => [j.meta.id, j.meta.profileId]));
    const retried = planRestore(shared, "merge", { ...empty(plan.prefs), journeyOwners });
    expect(retried.cars).toBe(0);
    expect(retried.journeys).toEqual([]);
    expect(retried.journeyRepairs).toHaveLength(2);
    const anotherFile = reread(make(mine, [trip("shared", "a"), trip("other", "b")], true)).backup;
    expect(planRestore(anotherFile, "merge", empty(plan.prefs)).cars).toBe(2);
  });

  it("does not trust VINs or fingerprints present in a file marked anonymous", () => {
    const mine = prefsWith(car("a", "Local", VIN_A));
    const original = make(prefsWith({ ...car("a", "Importado", VIN_A), fingerprint: "ecu" }));
    const tampered = { ...original, anonymous: true };
    const plan = planRestore(tampered, "merge", empty(mine));
    expect(plan.prefs.profiles[0]).toEqual(mine.profiles[0]);
    expect(plan.prefs.profiles[1]).toMatchObject({ vin: null, fingerprint: undefined });
  });

  it("repairs samples only when the trip ID and mapped owner both match", () => {
    const mine = prefsWith(car("x", "Meu carro", VIN_A), car("z", "Outro"));
    const journeyOwners = new Map([["same", "x"], ["different", "z"], ["orphan", "x"]]);
    const plan = planRestore(file(trip("same", "a"), trip("different", "a"), trip("orphan", "z")), "merge", {
      ...empty(mine), journeyOwners,
    });
    expect(plan.journeys).toEqual([]);
    expect(plan.journeyRepairs).toEqual([{ id: "same", profileId: "x", log: trip("same", "a").log }]);
    expect(plan.orphans).toBe(2);
  });

  it("replace takes settings from the file and preserves existing trips and their profiles", () => {
    const mine = prefsWith(car("x", "Meu carro"));
    const plan = planRestore(file(trip("j1", "a"), trip("j2", "a")), "replace", {
      ...empty(mine), journeyOwners: new Map([["j1", "x"]]),
    });
    expect(plan.prefs.profiles.map((p) => p.id)).toEqual(["x", "a", "b"]);
    expect(plan.journeys.map((j) => j.meta.id)).toEqual(["j2"]);
    expect(plan.storage["trips:a"]).toBeDefined();
  });

  it("keeps remembered protocols with their car, and leaves adapters out of anonymous copies", () => {
    const fromFile = { ...prefsWith(car("a", "Onix", VIN_A), car("b", "Gol")), protocolMemory: { "a\nserial:COM3": "7", "b\nserial:COM3": "6" } };
    const { backup } = reread(make(fromFile));
    // Here, the file's "a" is this computer's "x" (same chassis number): its protocol follows it.
    const mine = prefsWith(car("x", "Meu carro", VIN_A));
    const plan = planRestore(backup, "replace", empty(mine));
    expect(plan.prefs.protocolMemory).toEqual({ "x\nserial:COM3": "7", "b\nserial:COM3": "6" });
    expect(planRestore(backup, "merge", empty(mine)).prefs.protocolMemory).toEqual({});
    const anonymous = JSON.stringify(make(fromFile, [], true));
    expect(anonymous).not.toContain("COM3");
  });

  it("counts per-car storage and remembered protocols that have no owner in the file", () => {
    const original = file();
    const backup = {
      ...original,
      storage: { ...original.storage, "trips:elsewhere": '{"a":1}' },
      prefs: { ...parsePrefs(original.prefs), protocolMemory: { "elsewhere\nserial:COM3": "7" } },
    };
    for (const mode of ["replace", "merge"] as const) {
      const plan = planRestore(backup, mode, empty(prefsWith(car("elsewhere", "Local"))));
      expect(plan.storage["trips:elsewhere"]).toBeUndefined();
      expect(plan.prefs.protocolMemory["elsewhere\nserial:COM3"]).toBeUndefined();
      expect(plan.orphans).toBe(2);
    }
  });

  it("restores named panels from complete backups and leaves them out of anonymous ones", () => {
    const mine = { ...prefsWith(car("a", "Local")), savedPanels: [{ title: "Meu painel", keys: ["rpm"] }] };
    const fromFile = { ...mine, savedPanels: [
      { title: "MEU PAINEL", keys: ["oil_temp"] }, { title: "Estrada", keys: ["speed"] },
    ] };
    const { backup } = reread(make(fromFile));
    expect(planRestore(backup, "merge", empty(mine)).prefs.savedPanels)
      .toEqual([mine.savedPanels[0], fromFile.savedPanels[1]]);
    expect(planRestore(backup, "replace", empty(mine)).prefs.savedPanels).toEqual(fromFile.savedPanels);
    const { backup: anonymous } = reread(make(fromFile, [], true));
    expect(parsePrefs(anonymous.prefs).savedPanels).toEqual([]);
    expect(planRestore(anonymous, "replace", empty(mine)).prefs.savedPanels).toEqual(mine.savedPanels);
  });

  it("reports a failed preferences write and keeps current settings in memory", () => {
    const before = prefs();
    vi.stubGlobal("localStorage", { setItem: () => { throw new Error("quota"); } });
    try {
      expect(() => replacePrefs(prefsWith(car("next", "Outro carro")))).toThrow("quota");
      expect(prefs()).toBe(before);
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("keeps restored meters when the window persists on unload", () => {
    const values = new Map<string, string>();
    const window = new EventTarget();
    vi.stubGlobal("window", window);
    vi.stubGlobal("localStorage", {
      getItem: (key: string) => values.get(key) ?? null,
      setItem: (key: string, value: string) => values.set(key, value),
    });
    try {
      const id = prefs().activeProfile;
      const original = meters();
      original.a.distanceKm = 20;
      initTrip();
      saveMeters(id, { ...original, a: { ...original.a, distanceKm: 250 } });
      refreshRestoredTripEntry(`trips:${id}`);
      window.dispatchEvent(new Event("beforeunload"));
      expect(loadMeters(id).a.distanceKm).toBe(250);
    } finally {
      vi.unstubAllGlobals();
    }
  });
});

describe("damaged optional fields of a trip", () => {
  it("drops only the damaged optional fields, keeps the trip and its good ones", () => {
    const good = JSON.parse(JSON.stringify(make(prefsWith(car("a", "Onix")), [trip("j1", "a")])));
    Object.assign(good.journeys[0].meta, { cuts: "abc", methods: ["xx"], fuelSnapshot: { fuel: 1 }, fuelL: 3.5, ethanolPercent: "x", fuelKm: null, extra: "lixo", active: true });
    const r = parseBackup(JSON.stringify(good));
    if ("error" in r) throw new Error(r.error);
    const meta = r.backup.journeys[0].meta;
    expect(r.skipped).toBe(0);
    expect(meta).toMatchObject({ id: "j1", fuelL: 3.5 });
    for (const key of ["cuts", "methods", "fuelSnapshot", "ethanolPercent", "fuelKm", "extra", "active"]) expect(meta).not.toHaveProperty(key);
  });

  it("keeps valid cuts and refuses a row without time", () => {
    const good = JSON.parse(JSON.stringify(make(prefsWith(car("a", "Onix")), [trip("j1", "a"), trip("j2", "a")])));
    good.journeys[0].meta.cuts = [[1, 5]];
    good.journeys[1].log.rows = [[null, 1, 800]];
    const r = parseBackup(JSON.stringify(good));
    if ("error" in r) throw new Error(r.error);
    expect(r.backup.journeys.map((j) => j.meta.id)).toEqual(["j1"]);
    expect(r.backup.journeys[0].meta.cuts).toEqual([[1, 5]]);
    expect(r.skipped).toBe(1);
  });
});
