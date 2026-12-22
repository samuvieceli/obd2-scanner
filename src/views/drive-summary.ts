// Post-trip summary card: when the engine stops or the connection ends after a
// drive of 2 minutes or more, a notice offers it without taking the screen. The
// last summary can be opened again from the dashboard's trip box.
import { activeAlerts } from "../alerts";
import { CURRENCY, tripCost } from "../cost";
import { fmtNum, getLang, pidText, t } from "../i18n";
import { prefs, profile } from "../prefs";
import { addDrive, driveCoverage, driveEconomy, driveHasFuel, storedDrive, type StoredDrive, type DriveOrigin } from "../drives";
import { copyCard, drawCard, type Line } from "../share";
import { emit, hasLiveReadings, isDemo, notSaving, on, recentValues, state } from "../store";
import { Drive, type DriveSummary } from "../summary";
import { captureFuelSnapshot, replayFuelSnapshot, trip } from "../trip";
import { checkpointState, isSeeking, playbackTimeMs } from "../playback";
import { button, fmtValue, h, openModal, unitOf, type Modal } from "../ui";
import { consumption, displayUnit, toDisplay } from "../units";
import { coverageNote, coverageText } from "./drive-history";
import { gradeCharge } from "../battery";

const drive = new Drive();
let lastT: number | null = null;
/** The newest finished drive, kept until the app closes. */
export let lastDrive: StoredDrive | null = null;
export function lastDriveForProfile() {
  return lastDrive?.profileId === profile().id ? lastDrive : null;
}

let open: Modal | null = null;

/** Finished drive waiting in the notice at the top of the window. */
let notice: { summary: DriveSummary; shareable: boolean } | null = null;

function setNotice(next: typeof notice) {
  if (next === notice) return;
  notice = next;
  emit("drive-summary");
}

/** Draws the notice in the banner of the main window ("drive-summary" topic). */
export function renderSummaryNotice(el: HTMLElement) {
  el.hidden = !notice;
  el.replaceChildren();
  if (!notice) return;
  const { summary: s, shareable } = notice;
  const distance = s.distanceKm > 0.05 ? `, ${fmtNum(toDisplay("km", s.distanceKm), 1)} ${displayUnit("km")}` : "";
  el.append(
    h("span", { class: "grow" }, t("summary.notice", { drive: duration(s.runningS) + distance })),
    button(t("summary.view"), () => {
      setNotice(null);
      showSummary(s, shareable && !notSaving());
    }, "primary"),
    button(t("common.close"), () => setNotice(null), "ghost"),
  );
}

const duration = (s: number) => {
  const m = Math.round(s / 60);
  return m >= 60 ? `${Math.floor(m / 60)} h ${String(m % 60).padStart(2, "0")} min` : `${m} min`;
};

/** Label/value pairs of a summary, shared by the card and the copied image. */
export function summaryRows(s: DriveSummary): [string, string][] {
  const rows: [string, string][] = [];
  const pct = (x: number) => (s.runningS > 0 ? ` (${fmtNum((x / s.runningS) * 100, 0)}%)` : "");
  rows.push([t("summary.duration"), duration(s.runningS)]);
  rows.push([t("summary.moving"), duration(s.movingS) + pct(s.movingS)]);
  rows.push([t("summary.idle"), duration(s.idleS) + pct(s.idleS)]);
  if (s.distanceKm > 0.05) rows.push([t("summary.distance"), `${fmtNum(toDisplay("km", s.distanceKm), 1)} ${displayUnit("km")}`]);
  if (s.avgMovingKmh !== undefined) rows.push([t("summary.avgSpeed"), `${fmtValue("speed", s.avgMovingKmh)} ${unitOf("speed")}`]);
  if (s.maxSpeed !== undefined) rows.push([t("summary.maxSpeed"), `${fmtValue("speed", s.maxSpeed)} ${unitOf("speed")}`]);
  if (s.maxRpm !== undefined) rows.push([t("summary.maxRpm"), `${fmtValue("rpm", s.maxRpm)} ${unitOf("rpm")}`]);
  if (s.maxCoolant !== undefined) rows.push([t("summary.maxCoolant"), `${fmtValue("coolant_temp", s.maxCoolant)} ${unitOf("coolant_temp")}`]);
  if (s.minBatteryRunning !== undefined) {
    // Same verdict as the battery test and the check before the road (limits.ts).
    const verdict = t(`summary.batteryVerdict.${gradeCharge(s.minBatteryRunning).note ?? "ok"}`);
    rows.push([t("summary.minBattery"), `${fmtValue("battery_voltage", s.minBatteryRunning)} ${unitOf("battery_voltage")}: ${verdict}`]);
  }
  if (driveHasFuel(s)) {
    // Litres and cost cover the whole drive only when the fuel flow was read
    // almost all the time (the trip computer may have started halfway).
    const cover = driveCoverage(s);
    rows.push([t("summary.fuel"), coverageText(`${fmtNum(toDisplay("L", s.fuelL), 2)} ${displayUnit("L")}`, cover)]);
    const kmpl = driveEconomy(s);
    if (kmpl !== undefined) {
      const [v, unit] = consumption(kmpl);
      rows.push([t("summary.economy"), `${fmtNum(v, 1)} ${unit}`]);
    }
    if (s === lastDrive) {
      const { cost, fuelRegion } = lastDrive;
      if (cost !== undefined && fuelRegion && cover !== "none") {
        rows.push([t("cost.trip"), coverageText(`${CURRENCY[fuelRegion]} ${fmtNum(cost, 2)}`, cover)]);
      }
      return rows;
    }
    const context = state.playback ? replayFuelSnapshot() : captureFuelSnapshot();
    if (context && cover !== "none") {
      const c = tripCost(s.fuelL, context.fuel, state.latest.ethanol_percent, prefs().fuelPrices, context.fuelRegion);
      if (c.cost !== undefined) rows.push([t("cost.trip"), coverageText(`${CURRENCY[context.fuelRegion]} ${fmtNum(c.cost, 2)}`, cover)]);
    }
  }
  return rows;
}

/** Why the litres or the cost are partial or missing; empty when the whole drive was read. */
export const fuelNote = (s: DriveSummary) => (driveHasFuel(s) ? coverageNote(s.fuelTimeS, s.runningS) : "");

function alertText(s: DriveSummary): string {
  return s.alerts.length ? t("summary.alerts", { names: s.alerts.map((k) => pidText(k).name).join(", ") }) : t("summary.noAlerts");
}


export function closeSummary() {
  const modal = open;
  open = null;
  modal?.close();
}

export function showSummary(s: DriveSummary, shareable = !notSaving()) {
  closeSummary();
  const title = t(s.reason === "engine_off" ? "summary.titleOff" : "summary.titleLost");
  const copy = () => {
    if (!shareable) return;
    const lines: Line[] = summaryRows(s).map(([k, v]) => ({ text: `${k}: ${v}` }));
    if (fuelNote(s)) lines.push({ text: fuelNote(s), gap: true });
    lines.push({ text: alertText(s), gap: !fuelNote(s), bold: s.alerts.length > 0 });
    void copyCard(drawCard(title, lines), "obd2-resumo-viagem", () => shareable && !notSaving() && !isDemo());
  };
  const modal = openModal([
    h(
      "div",
      { class: "card sheet" },
      h("h2", null, title),
      h("p", { class: "muted small" }, new Date(s.endedAt).toLocaleTimeString(getLang(), { hour: "2-digit", minute: "2-digit" })),
      h(
        "dl",
        { class: "kv" },
        summaryRows(s).flatMap(([k, v]) => [h("dt", null, k), h("dd", null, v)]),
      ),
      fuelNote(s) ? h("p", { class: "alert alert-warning", role: "status" }, fuelNote(s)) : "",
      h("p", { class: s.alerts.length ? "alert" : "muted" }, alertText(s)),
      h("p", { class: "muted small" }, t("summary.note")),
      h(
        "div",
        { class: "row" },
        shareable ? button(t("share.copy"), copy, "secondary", { title: t("share.help") }) : null,
        button(t("common.close"), closeSummary, "primary"),
      ),
    ),
  ], { label: title, closeOnBackdrop: "click", onClose: () => { if (open === modal) open = null; } });
  open = modal;
  (modal.dialog.querySelector(".btn-primary") as HTMLElement | null)?.focus();
}

let origin: (DriveOrigin & { demo: boolean; region: StoredDrive["fuelRegion"] }) | null = null;

/** A reconnection found another car: the running drive ends here, with the profile it started with. */
/** A drive is being counted now (the car moved since the last summary). */
export const driveInProgress = () => drive.started;

export function endDriveForOtherVehicle() {
  const s = drive.finish("disconnected");
  drive.reset();
  lastT = null;
  finished(s);
}

function finished(s: DriveSummary | undefined) {
  const from = origin;
  origin = null;
  if (!s) return;
  const unsaved = !from || from.demo || notSaving() || !prefs().profiles.some((p) => p.id === from.profileId);
  const p = profile();
  // Real drives go to the trip history and can be re-opened/shared; demo/unsaved/replays do not.
  if (!unsaved && !state.playback) {
    lastDrive = storedDrive(s, from, state.latest.ethanol_percent, p.id, prefs().fuelPrices, from.region ?? prefs().fuelRegion);
    addDrive(lastDrive);
    s = lastDrive;
  }
  emit("trip");
  // A jump in a replay passes over old drives: keep them without a notice.
  if (!isSeeking()) setNotice({ summary: s, shareable: !unsaved && !state.playback });
}

export function initDriveSummary(): () => void {
  let replaying = false;
  const offs = [
    on("frame", () => {
      if (!state.playback && !hasLiveReadings()) return;
      const t_ = state.lastFrameT;
      if (t_ === undefined) return;
      const dt = lastT === null ? 0 : t_ - lastT;
      lastT = t_;
      for (const k of activeAlerts) drive.noteAlert(k);
      const now = recentValues();
      const wasStarted = drive.started;
      const result = drive.push(dt, now, trip.lph, playbackTimeMs(), state.speedReadT, state.sampleTimes.battery_voltage);
      if (!wasStarted && drive.started) {
        setNotice(null);
        const p = profile();
        // A drive that starts before the car's profile is settled (or of a car
        // the person chose not to save) is shown but not kept.
        const { fuel, fuelRegion } = captureFuelSnapshot();
        origin = { profileId: p.id, fuel, region: fuelRegion, ethanolPercent: state.latest.ethanol_percent, demo: notSaving() };
      }
      if (result) finished(result);
    }),
    on("connection", () => {
      if (!state.playback && !hasLiveReadings()) {
        lastT = null;
        drive.resetVoltage();
      }
      if (state.connection !== "connected" && !state.playback) {
        finished(drive.finish("disconnected"));
      }
    }),
    checkpointState(() => {
      const restore = drive.checkpoint();
      const savedOrigin = origin;
      const at = lastT;
      return () => {
        restore();
        origin = savedOrigin;
        lastT = at;
      };
    }),
    on("seek", () => {
      drive.reset();
      origin = null;
      lastT = null;
    }),
    // Replays are not real drives of this session: start fresh around them.
    on("playback", () => {
      if (!!state.playback !== replaying) {
        replaying = !!state.playback;
        setNotice(null);
        drive.reset();
        origin = null;
        lastT = null;
      }
    }),
  ];
  return () => {
    offs.forEach((f) => f());
    closeSummary();
    setNotice(null);
    drive.reset();
    origin = null;
    lastT = null;
    lastDrive = null;
  };
}
