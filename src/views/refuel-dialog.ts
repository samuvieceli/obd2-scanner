// "Abasteci" window: asks how much fuel the pump showed (litres or gallons), shows what the program
// calculated since "Tanque cheio" and applies the pump calibration (refuel.ts).
import { fmtNum, getLang, t } from "../i18n";
import { button, h, lockBackground, toast } from "../ui";
import { displayUnit, fromDisplay, toDisplay } from "../units";
import { MIN_CALC_L, MIN_KM, type FillResult } from "../refuel";
import { correction, fillTracker, finishFill } from "../trip";
import { profile } from "../prefs";
import { ask } from "@tauri-apps/plugin-dialog";

let open: HTMLElement | null = null;

let unlock: (() => void) | null = null;

function close() {
  open?.remove();
  open = null;
  unlock?.();
  unlock = null;
}

/** Amount of fuel in the chosen volume unit, e.g. "38,5 L" or "10.2 gal". */
export const volumeText = (litres: number) => `${fmtNum(toDisplay("L", litres), 1)} ${displayUnit("L")}`;
/** Distance in the chosen unit, e.g. "412 km" or "256 mi". */
export const distanceText = (km: number) => `${fmtNum(toDisplay("km", km), 0)} ${displayUnit("km")}`;

/** Lower limits of a calibration, in the chosen units. */
const limits = () => ({ minDist: distanceText(MIN_KM), minVol: volumeText(MIN_CALC_L) });

function resultText(r: FillResult, first: boolean): string {
  const vars = { pump: volumeText(r.pumpL), calc: volumeText(r.calcL), dist: distanceText(r.distanceKm), pct: fmtNum(r.estimate * 100, 0), ...limits() };
  if (!r.used) {
    if (r.method === "map" && (r.reason === "short" || r.reason === "outOfRange" || r.reason === "gaps")) return t(`refuel.rejected.map_${r.reason}`, vars);
    return t(`refuel.rejected.${r.reason ?? "short"}`, vars);
  }
  const p = profile();
  return t(first ? "refuel.mapFirst" : `refuel.applied.${r.method}`, { ...vars, now: fmtNum((r.method === "map" ? p.volumetricEff ?? 0 : p.mafFactor) * 100, 0) });
}

export function openRefuelDialog() {
  const f = fillTracker();
  if (!f) return;
  close();
  const current = correction(f.method);
  const calcL = current === null ? null : f.baseL * current;
  const short = f.distanceKm + 1e-9 < MIN_KM || (f.method === "maf" && calcL !== null && calcL < MIN_CALC_L);
  const unit = displayUnit("L");
  const input = h("input", { type: "text", inputmode: "decimal", placeholder: fmtNum(0, 1), "aria-label": t("refuel.pumpLitres", { unit }) }) as HTMLInputElement;
  const confirm = async () => {
    // Typed in the chosen unit (litres or gallons), kept in litres.
    const v = fromDisplay("L", Number(input.value.trim().replace(",", ".")));
    if (!Number.isFinite(v) || v < 0.5 || v > 200) {
      toast(t("refuel.badLitres"), "error");
      input.focus();
      return;
    }
    let r = finishFill(v, f);
    close();
    if (r?.reason === "outlier") {
      const ok = await ask(t("refuel.confirmOutlier", { pct: fmtNum(r.estimate * 100, 0) }), {
        kind: "warning", okLabel: t("refuel.useFill"), cancelLabel: t("refuel.discardFill"),
      }).catch(() => false);
      r = finishFill(v, f, ok ? "accept" : "discard");
    }
    if (r) toast(resultText(r, current === null), r.used ? "ok" : "info");
  };
  input.addEventListener("keydown", (e) => {
    if (e.key === "Enter") confirm();
  });
  const box = h(
    "div",
    {
      class: "overlay",
      role: "dialog",
      "aria-modal": "true",
      "aria-label": t("refuel.done"),
      onclick: (e: Event) => e.target === box && close(),
      onkeydown: (e: KeyboardEvent) => e.key === "Escape" && close(),
    },
    h(
      "div",
      { class: "card sheet" },
      h("h2", null, t("refuel.done")),
      h(
        "dl",
        { class: "kv" },
        h("dt", null, t("refuel.since")),
        h("dd", null, new Date(f.since).toLocaleDateString(getLang())),
        h("dt", null, t("trip.distance")),
        h("dd", null, distanceText(f.distanceKm)),
        calcL === null ? null : h("dt", null, t("refuel.calculated")),
        calcL === null ? null : h("dd", null, volumeText(calcL)),
      ),
      h("p", { class: "alert small" }, t("refuel.fillRule")),
      short ? h("p", { class: "alert" }, t(f.method === "map" ? "refuel.mapTooShort" : "refuel.tooShort", limits())) : h("p", { class: "muted small" }, t("refuel.askHint")),
      h("label", { class: "field" }, h("span", null, t("refuel.pumpLitres", { unit })), input),
      h("div", { class: "row" }, button(t("refuel.confirm"), confirm, "primary"), button(t("common.cancel"), close, "ghost")),
    ),
  );
  unlock = lockBackground();
  document.body.append(box);
  open = box;
  input.focus();
}
