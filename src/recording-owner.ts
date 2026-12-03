import { ask } from "@tauri-apps/plugin-dialog";
import { t } from "./i18n";
import { prefs, profile, STANDARD_PROFILE, type Profile } from "./prefs";
import { notSaving, state } from "./store";
import { toast } from "./ui";
import { normalizeVin } from "./vin";

export function canImportVehicleData(): boolean {
  return !notSaving() && state.connection !== "connecting" && !state.restoringBackup && !state.deletingProfile;
}

export interface RecordingIdentity {
  adapter: string;
  vin?: string | null;
}

export function recordingIsDemo(identity: RecordingIdentity): boolean {
  return identity.adapter.includes("(Demo") || identity.adapter === "Demo";
}

export function profileForRecordingVin(identity: RecordingIdentity): Profile | undefined {
  const vin = normalizeVin(identity.vin);
  return vin ? prefs().profiles.find((p) => p.id !== STANDARD_PROFILE && p.vin === vin) : undefined;
}

/** Import into the VIN's profile, or confirm an explicit owner for a VIN-less file. */
export async function importOwner(identity: RecordingIdentity): Promise<Profile | null> {
  if (recordingIsDemo(identity)) {
    toast(t("carSave.importDemo"), "info");
    return null;
  }
  if (!canImportVehicleData() || profile().id === STANDARD_PROFILE) {
    toast(t("carSave.importBlocked"), "info");
    return null;
  }
  const vin = normalizeVin(identity.vin);
  if (vin) {
    const owner = profileForRecordingVin(identity);
    if (!owner) toast(t("carSave.importNoProfile", { vin }), "info");
    else if (owner.id !== profile().id) toast(t("carSave.importOther", { name: owner.name }), "info");
    return owner ?? null;
  }
  const active = profile();
  const { connectionId, linkRevision } = state;
  const yes = await ask(t("carSave.importNoVinQuestion", { name: active.name }), {
    title: t("journey.import"),
    okLabel: t("carSave.yes"),
    cancelLabel: t("carSave.no"),
  }).catch(() => false);
  if (!yes) toast(t("carSave.importNoVinNo"), "info");
  return yes && canImportVehicleData() && state.connectionId === connectionId &&
    state.linkRevision === linkRevision && profile().id === active.id ? profile() : null;
}
