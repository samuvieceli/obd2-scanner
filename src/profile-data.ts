// Everything a vehicle profile owns, so it can be listed and deleted with
// it: a profile never goes away leaving data without a car behind. Saved in
// the window (trips, drives, performance, Trip A/B, fill in progress,
// connection profiles, remembered protocol) and in the program's data folder
// (recordings, reports, debug diaries), found by profile id or VIN.
import { active, pendingJourneys, profileJourneysRemoved } from "./journey-live";
import { api } from "./api";
import { clearDrives, drivesOf } from "./drives";
import type { HistoryEntry } from "./history";
import { deleteJourney, listJourneys } from "./journey-store";
import { loadPerfResults, savePerfResults } from "./perf";
import { FIRST_PROFILE, STANDARD_PROFILE, prefs, replacePrefs, type Profile } from "./prefs";
import { normalizeVin } from "./vin";
import { readText, removeKey } from "./storage";

export interface ProfileData {
  journeys: string[];
  drives: number;
  perf: number;
  fills: number;
  /** Trip A/B or a tank being compared ("Tanque cheio"). */
  meters: boolean;
  links: number;
  history: string[];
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
  const pending = await pendingJourneys(p.id);
  const [journeys, history] = await Promise.all([
    listJourneys({ strict: true }),
    api.historyList(true),
  ]);
  return {
    journeys: [...new Set([...pending, ...journeys.filter((j) => j.profileId === p.id).map((j) => j.id)])].sort(),
    drives: drivesOf(p.id).length,
    perf: loadPerfResults().filter((r) => (r.profileId ?? FIRST_PROFILE) === p.id).length,
    fills: p.fills.length,
    meters: readText(`trips:${p.id}`) !== null || readText(`fill:${p.id}`) !== null,
    links: prefs().linkProfiles.filter((l) => l.carProfile === p.id).length,
    history: history.filter((e: HistoryEntry) => mine(e.vehicle.profileId, e.vehicle.vin)).map((e) => e.id),
  };
}

export function isEmpty(d: ProfileData): boolean {
  return !d.journeys.length && !d.drives && !d.perf && !d.fills && !d.meters && !d.links && !d.history.length;
}

/**
 * Deletes `p` and everything it owns. The profile itself goes last, and only
 * when every item went: a failure keeps it, so nothing is left without a car.
 */
export async function deleteProfile(p: Profile, d: ProfileData, feedback?: {
  reconfirm: (latest: ProfileData) => Promise<boolean>;
  nativeFailure?: (error: unknown) => void;
  partial: (removed: ProfileData, pending: number) => void;
}): Promise<boolean> {
  if (p.id === STANDARD_PROFILE || prefs().profiles.length <= 1) return false;
  if (active?.meta.profileId === p.id) return false;
  const removed = new Set<string>();
  const done: ProfileData = { journeys: [], history: [], drives: 0, perf: 0, meters: false, fills: 0, links: 0 };
  let complete = false;
  try {
    let latest = await profileData(p);
    while (JSON.stringify(latest) !== JSON.stringify(d)) {
      if (!feedback || !await feedback.reconfirm(latest)) return false;
      d = latest;
      latest = await profileData(p);
    }
    // The native command validates the entire inventory before deleting anything.
    try {
      await api.historyRemoveProfileData({ profileId: p.id, profileName: p.name, vin: p.vin, demo: false, timeZone: null });
    } catch (error) {
      feedback?.nativeFailure?.(error);
      return false;
    }
    done.history = [...d.history];
    if (!clearDrives(p.id)) return false;
    done.drives = d.drives;
    if (!savePerfResults(loadPerfResults().filter((r) => (r.profileId ?? FIRST_PROFILE) !== p.id))) return false;
    done.perf = d.perf;
    if (!removeKey(`trips:${p.id}`) || !removeKey(`fill:${p.id}`)) return false;
    done.meters = d.meters;
    for (const id of d.journeys) {
      if (!(await deleteJourney(id, p.id))) return false;
      removed.add(id);
      done.journeys.push(id);
    }
    const current = prefs();
    const profiles = current.profiles.filter((x) => x.id !== p.id);
    replacePrefs({
      ...current,
      profiles,
      activeProfile: current.activeProfile === p.id ? profiles[0].id : current.activeProfile,
      linkProfiles: current.linkProfiles.filter((l) => l.carProfile !== p.id),
      linkChoices: current.linkChoices.filter((entry) => entry.carProfile !== p.id),
      protocolMemory: Object.fromEntries(Object.entries(current.protocolMemory).filter(([key]) => !key.startsWith(`${p.id}\n`))),
    });
    complete = true;
    return true;
  } catch {
    return false;
  } finally {
    const pending = profileJourneysRemoved(p.id, removed, complete);
    if (!complete && !isEmpty(done)) feedback?.partial(done, pending);
  }
}
