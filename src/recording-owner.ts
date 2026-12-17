import { privacyPending, privacySaving } from "./privacy";
import { t } from "./i18n";
import { prefs, profile, STANDARD_PROFILE, type Profile } from "./prefs";
import { isDemo, notSaving, state } from "./store";
import { confirmSheet, toast } from "./ui";
import { normalizeVin } from "./vin";

export function canImportVehicleData(): boolean {
  return !notSaving() && state.connection !== "connecting" && !state.deletingProfile;
}

/**
 * Whether an existing real History item may be exported or copied (CSV, JSON,
 * Markdown, debug diary, clipboard, report preview PDF/HTML).
 * A real connection configured as "do not save" (`carSave === "off"`) only
 * stops recording new session data and does not block exporting an earlier
 * real History recording.
 */
export function canExportHistoryItem(demoItem = false): boolean {
  if (privacyPending() || privacySaving()) return false;
  if (isDemo() || demoItem || state.deletingProfile || state.connection === "connecting") return false;
  if (state.connection === "connected" && state.carSave === "pending") return false;
  return true;
}

export function historyExportBlockReason(demoItem = false): string | null {
  if (canExportHistoryItem(demoItem)) return null;
  if (privacyPending() || privacySaving()) return t("ai.privacyPending");
  return isDemo() || demoItem ? t("demoMode.note") : t("carSave.importBlocked");
}

export function historyMutateBlockReason(demoItem = false): string | null {
  if (!demoItem && canImportVehicleData()) return null;
  return isDemo() || demoItem ? t("demoMode.note") : t("carSave.importBlocked");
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
  const yes = await confirmSheet(t("carSave.importNoVinQuestion", { name: active.name }), {
    title: t("journey.import"),
    okLabel: t("carSave.yes"),
    cancelLabel: t("carSave.no"),
  }).catch(() => false);
  if (!yes) toast(t("carSave.importNoVinNo"), "info");
  return yes && canImportVehicleData() && state.connectionId === connectionId &&
    state.linkRevision === linkRevision && profile().id === active.id ? profile() : null;
}
