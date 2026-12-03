// Everything a vehicle profile owns, so it can be listed and deleted with
// it: a profile never goes away leaving data without a car behind. Saved in
// the window (trips, drives, performance, Trip A/B, fill in progress,
// connection profiles, remembered protocol) and in the program's data folder
// (recordings, reports, debug diaries, black box), found by profile id or VIN.
import { api } from "./api";
import { clearDrives, drivesOf } from "./drives";
import type { HistoryEntry } from "./history";
import { deleteJourney, listJourneys } from "./journey-store";
import { loadPerfResults, savePerfResults } from "./perf";
import { FIRST_PROFILE, STANDARD_PROFILE, prefs, replacePrefs, type Profile } from "./prefs";
import { normalizeVin } from "./vin";

export interface ProfileData {
  journeys: string[];
  drives: number;
  perf: number;
  fills: number;
  /** Trip A/B or a tank being compared ("Tanque cheio"). */
  meters: boolean;
  links: number;
  history: string[];
  blackbox: string[];
}

/** Prefer the saved profile id. Only VIN-only items use VIN as their owner. */
export function belongsTo(p: Profile, profileId: string | null | undefined, itemVin: string | null | undefined): boolean {
  if (profileId) return profileId === p.id;
  const vin = normalizeVin(p.vin);
  return !!vin && normalizeVin(itemVin) === vin;
}

const owns = (p: Profile) => (profileId: string | null | undefined, itemVin: string | null | undefined) => belongsTo(p, profileId, itemVin);

/** What `p` owns. Throws when a list cannot be read: deleting then would leave data behind. */
export async function profileData(p: Profile): Promise<ProfileData> {
  const mine = owns(p);
  const [journeys, history, blackbox] = await Promise.all([
    listJourneys({ strict: true }),
    api.historyList(true),
    api.listAutoRecordings(true),
  ]);
  return {
    journeys: journeys.filter((j) => j.profileId === p.id).map((j) => j.id),
    drives: drivesOf(p.id).length,
    perf: loadPerfResults().filter((r) => (r.profileId ?? FIRST_PROFILE) === p.id).length,
    fills: p.fills.length,
    meters: localStorage.getItem(`trips:${p.id}`) !== null || localStorage.getItem(`fill:${p.id}`) !== null,
    links: prefs().linkProfiles.filter((l) => l.carProfile === p.id).length,
    history: history.filter((e: HistoryEntry) => mine(e.vehicle.profileId, e.vehicle.vin)).map((e) => e.id),
    blackbox: blackbox.filter((r) => mine(r.owner, r.vin)).map((r) => r.name),
  };
}

export function isEmpty(d: ProfileData): boolean {
  return !d.journeys.length && !d.drives && !d.perf && !d.fills && !d.meters && !d.links && !d.history.length && !d.blackbox.length;
}

/**
 * Deletes `p` and everything it owns. The profile itself goes last, and only
 * when every item went: a failure keeps it, so nothing is left without a car.
 */
export async function deleteProfile(p: Profile, d: ProfileData): Promise<boolean> {
  if (p.id === STANDARD_PROFILE || prefs().profiles.length <= 1) return false;
  try {
    for (const id of d.journeys) if (!(await deleteJourney(id))) return false;
    for (const id of d.history) await api.historyDelete(id);
    for (const name of d.blackbox) await api.deleteAutoRecording(name);
    await api.aiRemoveProfileData({ profileId: p.id, profileName: p.name, vin: p.vin, demo: false, timeZone: null });
    if (!clearDrives(p.id)) return false;
    if (!savePerfResults(loadPerfResults().filter((r) => (r.profileId ?? FIRST_PROFILE) !== p.id))) return false;
    localStorage.removeItem(`trips:${p.id}`);
    localStorage.removeItem(`fill:${p.id}`);
    const current = prefs();
    const profiles = current.profiles.filter((x) => x.id !== p.id);
    replacePrefs({
      ...current,
      profiles,
      activeProfile: current.activeProfile === p.id ? profiles[0].id : current.activeProfile,
      linkProfiles: current.linkProfiles.filter((l) => l.carProfile !== p.id),
      linkChoice: current.linkProfiles.some((l) => l.carProfile === p.id && l.id === current.linkChoice) ? "auto" : current.linkChoice,
      protocolMemory: Object.fromEntries(Object.entries(current.protocolMemory).filter(([key]) => !key.startsWith(`${p.id}\n`))),
    });
    return true;
  } catch {
    return false;
  }
}
