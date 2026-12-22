// Trip history section ("Viagem" screen): every drive of 2 minutes or more
// is kept by itself (see drive-summary.ts). Shows this car's real averages
// per fuel, totals per month (distance, fuel, cost) and the drives one by
// one, each of which can be deleted.
import { clearDrives, compareByFuel, driveCoverage, driveEconomy, driveRegion, drivesOf, fuelGroup, monthlyTotals, removeDrive, type StoredDrive } from "../drives";
import type { FuelRegion } from "../fuels";
import { fmtNum, getLang, t } from "../i18n";
import { fuelCoverage, fuelCoverageShare, type FuelCoverage } from "../fuel-coverage";
import { prefs, profile } from "../prefs";
import { CURRENCY } from "../cost";
import { canImportVehicleData } from "../recording-owner";
import { on } from "../store";
import { button, clear, confirmSheet, fmtValue, h, preserveFocus, section, toast, unitOf } from "../ui";
import { consumption, displayUnit, toDisplay } from "../units";

const LATEST = 10;

export const economyText = (kmPerL: number | undefined) => {
  if (kmPerL === undefined) return "—";
  const [v, unit] = consumption(kmPerL);
  return `${fmtNum(v, 1)} ${unit}`;
};
export const distanceText = (km: number) => `${fmtNum(toDisplay("km", km), 1)} ${displayUnit("km")}`;
export function volumeText(litres: number): string {
  const volume = toDisplay("L", litres);
  const unit = displayUnit("L");
  return volume > 0 && volume < 0.05
    ? `< ${fmtNum(0.1, 1)} ${unit}`
    : `${fmtNum(volume, 1)} ${unit}`;
}
function driveCostText(d: StoredDrive) {
  const region = driveRegion(d);
  if (d.cost === undefined) return "";
  const cost = region ? moneyText(d.cost, region) : `? ${fmtNum(d.cost, 2)}`;
  return ` · ${coverageText(cost, driveCoverage(d))}`;
}

export const moneyText = (x: number | undefined, region: FuelRegion = prefs().fuelRegion) => (x === undefined ? "—" : `${CURRENCY[region]} ${fmtNum(x, 2)}`);
/**
 * Litres or cost with the coverage of the fuel reading: the plain value when
 * the whole trip was read, "(parcial)" when only part was, and a dash when
 * almost none was (the total would say nothing about the trip).
 */
export function coverageText(value: string, c: FuelCoverage): string {
  return c === "none" ? "—" : c === "partial" ? t("fuelCoverage.partial", { value }) : value;
}

/** The explanation that goes with a partial or missing fuel total (empty when whole). */
export function coverageNote(readS: number | undefined, dueS: number | undefined): string {
  const c = fuelCoverage(readS, dueS);
  if (c !== "partial" && c !== "none") return "";
  return t(c === "partial" ? "fuelCoverage.notePartial" : "fuelCoverage.noteNone", { pct: Math.floor((fuelCoverageShare(readS, dueS) ?? 0) * 100) });
}

const percent = (x: number | undefined) => (x === undefined ? "—" : `${fmtNum(x * 100, 0)}%`);

function table(head: string[], rows: (string | Node)[][]): HTMLElement {
  return h(
    "div",
    { class: "table-wrap" },
    h(
      "table",
      { class: "table" },
      h("thead", null, h("tr", null, head.map((c) => h("th", null, c)))),
      h("tbody", null, rows.map((r) => h("tr", null, r.map((c) => h("td", null, c))))),
    ),
  );
}

export function driveHistorySection(offs?: (() => void)[]): HTMLElement {
  const body = h("div");
  const notice = h("p", { class: "muted small" }, t("history.computerOff"));
  const card = section("", h("p", null, t("history.when")), h("p", { class: "muted" }, t("history.intro")), notice, body);
  const title = card.querySelector("h2")!;
  let showAll = false;
  /** Drive waiting for the second click on its delete button. */
  let deleting: number | null = null;

  const render = () => preserveFocus(body, () => {
    clear(body);
    const me = profile();
    title.textContent = t("history.title", { car: me.name });
    notice.hidden = prefs().tripComputer;
    const canEdit = canImportVehicleData();
    const drives = drivesOf(me.id);
    if (!drives.length) {
      body.append(h("p", { class: "muted" }, t("history.empty")));
      return;
    }
    const monthName = (m: string) => {
      const [y, mo] = m.split("-").map(Number);
      return new Date(y, mo - 1, 1).toLocaleDateString(getLang(), { month: "long", year: "numeric" });
    };
    const months = monthlyTotals(drives);
    const latest = [...drives].reverse();
    const shown = showAll ? latest : latest.slice(0, LATEST);
    body.append(
      h("h3", null, t("history.byFuel")),
      table(
        ["fuel", "drives", "distance", "economy", "idle", "maxCoolant"].map((c) => t(`history.col.${c}`)),
        compareByFuel(drives).map((s) => [
          t(`history.group.${s.group}`),
          String(s.drives),
          distanceText(s.distanceKm),
          h("strong", null, economyText(s.kmPerL)),
          percent(s.idleShare),
          s.maxCoolant === undefined ? "—" : `${fmtValue("coolant_temp", s.maxCoolant)} ${unitOf("coolant_temp")}`,
        ]),
      ),
      h("p", { class: "muted small" }, t("history.note")),
      h("h3", null, t("history.byMonth")),
      table(
        ["month", "drives", "distance", "fuelUsed", "economy", "cost"].map((c) => t(`history.col.${c}`)),
        months.map((m) => [
          monthName(m.month),
          String(m.drives),
          distanceText(m.distanceKm),
          m.hasFuel ? volumeText(m.fuelL) + (m.partialFuel ? " **" : "") : m.partialFuel ? "— **" : "—",
          economyText(m.kmPerL),
          !m.costs.size ? "—" : [...m.costs].map(([region, cost]) => moneyText(cost, region)).join(" / ") + (m.noCost ? " *" : "") + (m.partialFuel ? " **" : ""),
        ]),
      ),
      months.some((m) => m.noCost && m.costs.size) ? h("p", { class: "muted small" }, t("history.costPartial")) : "",
      months.some((m) => m.partialFuel) ? h("p", { class: "muted small" }, t("history.fuelPartial")) : "",
      h("h3", null, t("history.latest")),
      h(
        "ul",
        { class: "plain-list history-list" },
        shown.map((d: StoredDrive) =>
          h(
            "li",
            null,
            h(
              "span",
              { class: "grow" },
              h("span", { class: "muted" }, new Date(d.endedAt).toLocaleString(getLang(), { dateStyle: "short", timeStyle: "short" })),
              " · ",
              distanceText(d.distanceKm),
              " · ",
              economyText(driveEconomy(d)),
              driveCostText(d),
              " · ",
              t(`history.group.${fuelGroup(d)}`),
            ),
            button(
              deleting === d.endedAt ? t("history.deleteConfirm") : t("history.delete"),
              () => {
                if (!canImportVehicleData()) {
                  toast(t("carSave.importBlocked"), "info");
                  return;
                }
                if (deleting !== d.endedAt) {
                  deleting = d.endedAt;
                  render();
                  return;
                }
                if (!removeDrive(me.id, d.endedAt)) toast(t("history.changeFailed"), "error");
                deleting = null;
                render();
              },
              deleting === d.endedAt ? "danger" : "ghost",
              { "data-focus-id": `drive-del:${d.endedAt}`, class: `btn btn-sm btn-${deleting === d.endedAt ? "danger" : "ghost"}`, disabled: !canEdit, title: !canEdit ? t("carSave.importBlocked") : undefined },
            ),
          ),
        ),
      ),
      latest.length > LATEST
        ? button(t(showAll ? "history.showLess" : "history.showAll", { n: latest.length }), () => {
            showAll = !showAll;
            render();
          }, "secondary", { "data-focus-id": "drive-show-all" })
        : "",
      " ",
      button(
        t("history.clear"),
        async () => {
          if (!canImportVehicleData()) {
            toast(t("carSave.importBlocked"), "info");
            return;
          }
          const ok = await confirmSheet(t("history.clearQuestion", { name: me.name }), {
            title: t("history.clear"),
            kind: "warning",
            okLabel: t("history.clear"),
            cancelLabel: t("common.cancel"),
          }).catch(() => false);
          if (!ok || !canImportVehicleData() || profile().id !== me.id) return;
          if (!clearDrives(me.id)) toast(t("history.changeFailed"), "error");
          deleting = null;
          render();
        },
        "ghost",
        { "data-focus-id": "drive-clear", disabled: !canEdit, title: !canEdit ? t("carSave.importBlocked") : undefined },
      ),
    );
  }, "drive-clear");

  render();
  offs?.push(on("trip", render), on("car-save", render), on("connection", render),
    on("units", render), on("prefs", render), on("profile", () => {
      deleting = null;
      showAll = false;
      render();
    }));
  return card;
}
