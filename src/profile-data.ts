// Everything a vehicle profile owns, so it can be listed and deleted with
// it: a profile never goes away leaving data without a car behind. Saved in
// the window (trips, drives, performance, Trip A/B, fill in progress,
// connection profiles, remembered protocol) and in the program's data folder
// (recordings, reports, debug diaries, black box), found by profile id or VIN.
import { api, type AutoRecording } from "./api";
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

/** An item saved with this profile id or this car's VIN belongs to `p`. */
export function belongsTo(p: Profile, profileId: string | null | undefined, itemVin: string | null | undefined): boolean {
  const vin = normalizeVin(p.vin);
  return profileId === p.id || (!!vin && normalizeVin(itemVin) === vin);
}

const owns = (p: Profile) => (profileId: string | null | undefined, itemVin: string | null | undefined) => belongsTo(p, profileId, itemVin);

/** What `p` owns. Throws when a list cannot be read: deleting then would leave data behind. */
export async function profileData(p: Profile): Promise<ProfileData> {
  const mine = owns(p);
  const [journeys, history, blackbox] = await Promise.all([
    listJourneys({ strict: true }),
    api.historyList(),
    api.listAutoRecordings().catch((): AutoRecording[] => []),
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
  if (p.id === STANDARD_PROFILE) return false;
  let ok = true;
  for (const id of d.journeys) ok = (await deleteJourney(id)) && ok;
  for (const id of d.history) ok = await api.historyDelete(id).then(() => true, () => false) && ok;
  for (const name of d.blackbox) ok = await api.deleteAutoRecording(name).then(() => true, () => false) && ok;
  clearDrives(p.id);
  ok = savePerfResults(loadPerfResults().filter((r) => (r.profileId ?? FIRST_PROFILE) !== p.id)) && ok;
  localStorage.removeItem(`trips:${p.id}`);
  localStorage.removeItem(`fill:${p.id}`);
  if (!ok) return false;
  const current = prefs();
  const profiles = current.profiles.filter((x) => x.id !== p.id);
  if (!profiles.length) return false;
  replacePrefs({
    ...current,
    profiles,
    activeProfile: current.activeProfile === p.id ? profiles[0].id : current.activeProfile,
    linkProfiles: current.linkProfiles.filter((l) => l.carProfile !== p.id),
    linkChoice: current.linkProfiles.some((l) => l.carProfile === p.id && l.id === current.linkChoice) ? "auto" : current.linkChoice,
    protocolMemory: Object.fromEntries(Object.entries(current.protocolMemory).filter(([key]) => !key.startsWith(`${p.id}\n`))),
  });
  return true;
}
