// Deleting a vehicle profile takes everything it owns, and keeps the profile
// when anything could not be deleted: no data is left without a car.
import { beforeEach, describe, expect, it, vi } from "vitest";
import { drivesOf } from "./drives";
import { setLang } from "./i18n";
import { loadPerfResults, savePerfResults } from "./perf";
import { newProfile, prefs, savePrefs } from "./prefs";
import { deleteProfile, isEmpty, profileData } from "./profile-data";

const VIN = "9BWAB45UXRT000123";
const mocked = vi.hoisted(() => ({
  historyList: vi.fn(),
  historyDelete: vi.fn(),
  historyRemoveProfileData: vi.fn(),
  journeys: [] as { id: string; profileId: string }[],
  deleteJourney: vi.fn(async () => true),
}));
vi.mock("./api", () => ({ isTauri: () => false, api: mocked }));
vi.mock("./journey-store", () => ({ listJourneys: async () => mocked.journeys, deleteJourney: mocked.deleteJourney }));

const entry = (id: string, profileId: string | null, vin: string | null) => ({ id, vehicle: { profileId, vin } });
let failRead = "";
let data = new Map<string, string>();
beforeEach(() => {
  data = new Map<string, string>();
  failRead = "";
  vi.stubGlobal("localStorage", {
    getItem: (k: string) => {
      if (k === failRead) throw new Error("blocked");
      return data.get(k) ?? null;
    },
    setItem: (k: string, v: string) => void data.set(k, v),
    removeItem: (k: string) => void data.delete(k),
  });
  setLang("pt-BR");
  vi.clearAllMocks();
  mocked.historyList.mockResolvedValue([entry("recording:1", "onix", VIN), entry("report:2", null, VIN), entry("recording:3", "other", null)]);
  mocked.historyDelete.mockResolvedValue(undefined);
  mocked.historyRemoveProfileData.mockResolvedValue(undefined);
  mocked.journeys = [{ id: "j1", profileId: "onix" }, { id: "j2", profileId: "other" }];
  const onix = { ...newProfile("Onix", "onix"), vin: VIN };
  savePrefs({
    profiles: [onix, newProfile("Outro", "other")], activeProfile: "onix",
    protocolMemory: { "onix\nserial:COM3": "6", "other\nserial:COM3": "7" },
    linkProfiles: [],
  });
  localStorage.setItem("trips:onix", "{}");
  localStorage.setItem("trips:other", "{}");
  savePerfResults([{ profileId: "onix", test: "0-100", timeS: 9, at: 1 }, { profileId: "other", test: "0-100", timeS: 10, at: 2 }] as never);
});

describe("deleting a vehicle profile", () => {
  it("lists what belongs to the car by profile and by VIN, and nothing of the others", async () => {
    const d = await profileData(prefs().profiles[0]);
    expect(d).toMatchObject({ journeys: ["j1"], history: ["recording:1", "report:2"], perf: 1, meters: true });
    expect(isEmpty(d)).toBe(false);
  });

  it("deletes the profile with everything it owns and leaves the other car untouched", async () => {
    const onix = prefs().profiles[0];
    expect(await deleteProfile(onix, await profileData(onix))).toBe(true);
    expect(mocked.deleteJourney).toHaveBeenCalledWith("j1", "onix");
    expect(mocked.deleteJourney).not.toHaveBeenCalledWith("j2", expect.anything());
    expect(mocked.historyDelete).not.toHaveBeenCalled();
    expect(mocked.historyRemoveProfileData).toHaveBeenCalledWith({
      profileId: "onix", profileName: "Onix", vin: VIN, demo: false, timeZone: null,
    });
    expect(localStorage.getItem("trips:onix")).toBeNull();
    expect(localStorage.getItem("trips:other")).not.toBeNull();
    expect(loadPerfResults().map((r) => r.profileId)).toEqual(["other"]);
    expect(prefs().profiles.map((p) => p.id)).toEqual(["other"]);
    expect(prefs().activeProfile).toBe("other");
    expect(Object.keys(prefs().protocolMemory)).toEqual(["other\nserial:COM3"]);
    expect(drivesOf("onix")).toEqual([]);
  });

  it("keeps the profile when an item could not be deleted", async () => {
    const error = { code: "history_partial", message: "locked" };
    mocked.historyRemoveProfileData.mockRejectedValueOnce(error);
    const feedback = { reconfirm: vi.fn(), partial: vi.fn(), nativeFailure: vi.fn() };
    const onix = prefs().profiles[0];
    expect(await deleteProfile(onix, await profileData(onix), feedback)).toBe(false);
    expect(feedback.nativeFailure).toHaveBeenCalledWith(error);
    expect(mocked.historyDelete).not.toHaveBeenCalled();
    expect(mocked.deleteJourney).not.toHaveBeenCalled();
    expect(localStorage.getItem("trips:onix")).toBe("{}");
    expect(prefs().profiles.map((p) => p.id)).toContain("onix");
  });

  it("keeps all data when the history inventory cannot be read", async () => {
    mocked.historyList.mockRejectedValueOnce(new Error("locked"));
    await expect(profileData(prefs().profiles[0])).rejects.toThrow("locked");
    expect(mocked.deleteJourney).not.toHaveBeenCalled();
    expect(mocked.historyDelete).not.toHaveBeenCalled();
  });
});

it("reconfirms changed data and reports partial removal without touching the other car", async () => {
  const p = prefs().profiles[0];
  const data = await profileData(p);
  mocked.journeys.push({ id: "j3", profileId: p.id });
  const feedback = { reconfirm: vi.fn().mockResolvedValue(false), partial: vi.fn() };
  expect(await deleteProfile(p, data, feedback)).toBe(false);
  expect(feedback.reconfirm).toHaveBeenCalledWith(expect.objectContaining({ journeys: ["j1", "j3"] }));
  expect(mocked.historyDelete).not.toHaveBeenCalled();
  feedback.reconfirm.mockResolvedValue(true);
  mocked.deleteJourney.mockResolvedValueOnce(true).mockResolvedValueOnce(false);
  expect(await deleteProfile(p, data, feedback)).toBe(false);
  expect(feedback.partial).toHaveBeenCalledWith(expect.objectContaining({ journeys: ["j1"], perf: 1, meters: true }), 0);
  expect(mocked.deleteJourney).not.toHaveBeenCalledWith("j2", expect.anything());
  expect(prefs().profiles[0].id).toBe(p.id);
});

describe("other cars' lists stay safe when a read fails", () => {
  const drive = (profileId: string, endedAt: number) => ({ profileId, endedAt, runningS: 300, distanceKm: 4, fuelL: 1, alerts: [], note: "kept field" });
  beforeEach(() => {
    data.set("driveHistory", JSON.stringify([drive("onix", 1), drive("other", 2)]));
  });

  for (const key of ["driveHistory", "perfResults"]) {
    it(`deletes nothing when ${key} cannot be read before the native step`, async () => {
      const onix = prefs().profiles[0];
      const d = await profileData(onix);
      failRead = key;
      expect(await deleteProfile(onix, d)).toBe(false);
      expect(mocked.historyRemoveProfileData).not.toHaveBeenCalled();
      expect(mocked.deleteJourney).not.toHaveBeenCalled();
      expect(prefs().profiles.map((p) => p.id)).toContain("onix");
    });

    it(`keeps the other car's entries when ${key} cannot be read after the native step, and can repeat`, async () => {
      const onix = prefs().profiles[0];
      const before = data.get(key);
      mocked.historyRemoveProfileData.mockImplementationOnce(async () => { failRead = key; });
      const partial = vi.fn();
      expect(await deleteProfile(onix, await profileData(onix), { reconfirm: vi.fn(), partial })).toBe(false);
      expect(partial).toHaveBeenCalled();
      expect(data.get(key)).toBe(before);
      expect(prefs().profiles.map((p) => p.id)).toContain("onix");
      failRead = "";
      expect(await deleteProfile(onix, await profileData(onix))).toBe(true);
      const left = JSON.parse(data.get(key)!) as { profileId: string }[];
      expect(left.map((x) => x.profileId)).toEqual(["other"]);
    });
  }

  it("refuses to list the car when a list is damaged", async () => {
    data.set("perfResults", "[{");
    await expect(profileData(prefs().profiles[0])).rejects.toThrow();
  });

  it("asks again when the car's entries changed with the same count", async () => {
    const onix = prefs().profiles[0];
    const d = await profileData(onix);
    savePerfResults([{ profileId: "onix", test: "0-100", timeS: 8, at: 5 }, { profileId: "other", test: "0-100", timeS: 10, at: 2 }] as never);
    const reconfirm = vi.fn().mockResolvedValue(false);
    expect(await deleteProfile(onix, d, { reconfirm, partial: vi.fn() })).toBe(false);
    expect(reconfirm).toHaveBeenCalled();
    expect(mocked.historyRemoveProfileData).not.toHaveBeenCalled();
  });

  it("keeps entries another car adds during the native step, with every field", async () => {
    const onix = prefs().profiles[0];
    mocked.historyRemoveProfileData.mockImplementationOnce(async () => {
      const list = JSON.parse(data.get("driveHistory")!);
      data.set("driveHistory", JSON.stringify([...list, drive("other", 3)]));
    });
    expect(await deleteProfile(onix, await profileData(onix))).toBe(true);
    expect(JSON.parse(data.get("driveHistory")!)).toEqual([drive("other", 2), drive("other", 3)]);
  });
});
