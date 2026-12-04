import { maxEfficiency, parseDecimal, validDisplacement, validEfficiency, type EngineSettings } from "../engine-settings";
import { fmtNum, t } from "../i18n";
import { h, infoTip } from "../ui";

let focusDisplacement = false;
export function goToDisplacement() {
  focusDisplacement = true;
  location.hash = "#/settings";
}

export function focusEngineField(page: HTMLElement) {
  if (!focusDisplacement) return;
  focusDisplacement = false;
  requestAnimationFrame(() => page.querySelector<HTMLInputElement>("#engine-displacement")?.focus());
}

export function engineFacts(engine: EngineSettings, calibrated: boolean, demo = false): [string, string][] {
  const facts: [string, string][] = [];
  if (engine.displacementL !== null) facts.push([t("settings.displacement"), `${fmtNum(engine.displacementL, 2)} L`]);
  if (engine.volumetricEff !== null) facts.push([
    t("settings.efficiency"),
    `${fmtNum(engine.volumetricEff * 100, 1)}% · ${t(demo ? "engine.demo" : calibrated ? "engine.calibrated" : "engine.manual")}`,
  ]);
  if (engine.turbo !== null) facts.push([t("engine.turbo"), t(engine.turbo ? "engine.yes" : "engine.no")]);
  return facts;
}

/** Uses text fields so both decimal separators work in every WebView locale. */
export function engineInputs(current: EngineSettings, { disabled = false, hideTurbo = false } = {}) {
  const displacement = h("input", {
    type: "text", inputmode: "decimal", disabled, value: current.displacementL ?? "",
    placeholder: t("engine.missingDisplacement"),
  }) as HTMLInputElement;
  const initialEfficiency = current.volumetricEff === null ? "" : String(Number((current.volumetricEff * 100).toFixed(4)));
  const efficiency = h("input", {
    type: "text", inputmode: "decimal", disabled, value: initialEfficiency, placeholder: t("engine.missingEfficiency"),
  }) as HTMLInputElement;
  const turbo = h("select", { disabled },
    [null, true, false].map((v) => h("option", { value: String(v), selected: v === current.turbo }, t(v === null ? "engine.unknown" : v ? "engine.yes" : "engine.no"))),
  ) as HTMLSelectElement;
  const selectedTurbo = () => hideTurbo || turbo.value === "null" ? null : turbo.value === "true";
  const hint = h("small", { class: "muted" });
  const updateHint = () => {
    const value = selectedTurbo();
    hint.textContent = t("engine.efficiencyRange", { max: maxEfficiency(value) * 100 }) + (value === false ? ` ${t("engine.aspiratedHint")}` : "");
  };
  turbo.addEventListener("change", updateHint);
  updateHint();
  const node = h("div", { class: "row wrap" },
    h("label", { class: "field" }, h("span", null, t("settings.displacement"), " ", infoTip(t("settings.displacementHelp"))), displacement, h("small", { class: "muted" }, t("engine.displacementRange"))),
    h("label", { class: "field" }, h("span", null, t("settings.efficiency"), " ", infoTip(t("settings.efficiencyHelp"))), efficiency, hint),
    hideTurbo ? null : h("label", { class: "field" }, h("span", null, t("engine.turbo")), turbo),
  );
  return {
    node, displacement,
    read(): Partial<EngineSettings> {
      const nextTurbo = selectedTurbo();
      return {
        displacementL: validDisplacement(parseDecimal(displacement.value)),
        ...(hideTurbo ? {} : { turbo: nextTurbo }),
        ...(efficiency.value !== initialEfficiency ? { volumetricEff: validEfficiency(parseDecimal(efficiency.value) / 100, nextTurbo) } : {}),
      };
    },
  };
}
