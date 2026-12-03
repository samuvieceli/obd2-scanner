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
  listAutoRecordings: vi.fn(),
  deleteAutoRecording: vi.fn(),
  aiRemoveProfileData: vi.fn(),
  journeys: [] as { id: string; profileId: string }[],
  deleteJourney: vi.fn(async () => true),
}));
vi.mock("./api", () => ({ isTauri: () => false, api: mocked }));
vi.mock("./journey-store", () => ({ listJourneys: async () => mocked.journeys, deleteJourney: mocked.deleteJourney }));

const entry = (id: string, profileId: string | null, vin: string | null) => ({ id, vehicle: { profileId, vin } });
beforeEach(() => {
  const data = new Map<string, string>();
  vi.stubGlobal("localStorage", {
    getItem: (k: string) => data.get(k) ?? null,
    setItem: (k: string, v: string) => void data.set(k, v),
    removeItem: (k: string) => void data.delete(k),
  });
  setLang("pt-BR");
  vi.clearAllMocks();
  mocked.historyList.mockResolvedValue([entry("recording:1", "onix", VIN), entry("report:2", null, VIN), entry("recording:3", "other", null)]);
  mocked.listAutoRecordings.mockResolvedValue([{ name: "a.json", vin: VIN }, { name: "b.json", vin: null }]);
  mocked.historyDelete.mockResolvedValue(undefined);
  mocked.deleteAutoRecording.mockResolvedValue(undefined);
  mocked.aiRemoveProfileData.mockResolvedValue(undefined);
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
    expect(d).toMatchObject({ journeys: ["j1"], history: ["recording:1", "report:2"], blackbox: ["a.json"], perf: 1, meters: true });
    expect(isEmpty(d)).toBe(false);
  });

  it("deletes the profile with everything it owns and leaves the other car untouched", async () => {
    const onix = prefs().profiles[0];
    expect(await deleteProfile(onix, await profileData(onix))).toBe(true);
    expect(mocked.deleteJourney).toHaveBeenCalledWith("j1");
    expect(mocked.deleteJourney).not.toHaveBeenCalledWith("j2");
    expect(mocked.historyDelete.mock.calls.map(([id]) => id)).toEqual(["recording:1", "report:2"]);
    expect(mocked.deleteAutoRecording).toHaveBeenCalledWith("a.json");
    expect(localStorage.getItem("trips:onix")).toBeNull();
    expect(localStorage.getItem("trips:other")).not.toBeNull();
    expect(loadPerfResults().map((r) => r.profileId)).toEqual(["other"]);
    expect(prefs().profiles.map((p) => p.id)).toEqual(["other"]);
    expect(prefs().activeProfile).toBe("other");
    expect(Object.keys(prefs().protocolMemory)).toEqual(["other\nserial:COM3"]);
    expect(drivesOf("onix")).toEqual([]);
  });

  it("keeps the profile when an item could not be deleted", async () => {
    mocked.historyDelete.mockRejectedValueOnce(new Error("locked"));
    const onix = prefs().profiles[0];
    expect(await deleteProfile(onix, await profileData(onix))).toBe(false);
    expect(prefs().profiles.map((p) => p.id)).toContain("onix");
  });

  it("keeps all data when the black box inventory cannot be read", async () => {
    mocked.listAutoRecordings.mockRejectedValueOnce(new Error("locked"));
    await expect(profileData(prefs().profiles[0])).rejects.toThrow("locked");
    expect(mocked.deleteJourney).not.toHaveBeenCalled();
    expect(mocked.historyDelete).not.toHaveBeenCalled();
  });

  it("does not claim a clip belonging to another profile when its VIN disagrees", async () => {
    mocked.listAutoRecordings.mockResolvedValue([{ name: "conflicting.json", owner: "other", vin: VIN }]);
    expect((await profileData(prefs().profiles[0])).blackbox).toEqual([]);
    expect((await profileData(prefs().profiles[1])).blackbox).toEqual(["conflicting.json"]);
  });
});
