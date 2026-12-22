import { maxEfficiency, parseDecimal, validDisplacement, validEfficiency, type EngineSettings } from "../engine-settings";
import { fmtNum, t } from "../i18n";
import { h, infoTip, openModal, button, toast } from "../ui";
import { profile, saveEngineSettings, saveProfile } from "../prefs";
import { emit, isSupported, needsMapProbe, on, recentValue, state } from "../store";
import { dieselVehicle } from "../trip";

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

export function initEnginePrompt() {
  on("map-sample", () => {
    if (!needsMapProbe() || isSupported("speed") && recentValue("speed") !== 0 || document.querySelector('dialog[open], [aria-modal="true"]')) return;
    const p = profile();
    const connection = state.connectionId;
    const revision = state.linkRevision;
    const fields = engineInputs(p, { hideTurbo: dieselVehicle() });
    const current = () => state.connectionId === connection && state.linkRevision === revision
      && state.connection === "connected" && state.carSave === "saving" && !state.playback && profile().id === p.id;
    const close = () => modal.close();
    const form = h("form", { class: "card sheet", onsubmit: (event: Event) => {
      event.preventDefault();
      if (!current()) return close();
      try {
        const change = fields.read();
        if (!change) return;
        saveEngineSettings(change, p.id);
        close();
      } catch {
        toast(t("engine.saveFailed"), "error");
      }
    } },
      h("h2", null, t("journey.engine.promptTitle")),
      h("p", null, t(dieselVehicle() ? "journey.engine.promptDiesel" : "journey.engine.promptHelp")),
      fields.node,
      h("div", { class: "row" },
        h("button", { class: "btn btn-primary", type: "submit" }, t("engine.save")),
        button(t("journey.engine.skip"), close, "ghost"),
      ),
    );
    const off = on("connection", () => { if (!current()) close(); });
    const modal = openModal([form], { label: t("journey.engine.promptTitle"), onClose: off });
    saveProfile({ enginePromptSeen: true }, p.id);
    emit("fuel-inputs");
    fields.displacement.focus();
  });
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
  let efficiencyEdited = false;
  efficiency.addEventListener("input", () => { efficiencyEdited = true; });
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
    reset() {
      displacement.value = String(current.displacementL ?? "");
      efficiency.value = initialEfficiency;
      efficiencyEdited = false;
      turbo.value = String(current.turbo);
      updateHint();
    },
    read(): Partial<EngineSettings> | null {
      const nextTurbo = selectedTurbo();
      const displacementL = validDisplacement(parseDecimal(displacement.value));
      const volumetricEff = validEfficiency(parseDecimal(efficiency.value) / 100, nextTurbo);
      if (displacement.value.trim() && displacementL === null) {
        toast(t("engine.displacementRange"), "error");
        displacement.focus();
        return null;
      }
      if (efficiency.value.trim() && volumetricEff === null) {
        toast(t("engine.efficiencyRange", { max: maxEfficiency(nextTurbo) * 100 }), "error");
        efficiency.focus();
        return null;
      }
      return {
        displacementL,
        ...(hideTurbo ? {} : { turbo: nextTurbo }),
        ...(efficiencyEdited ? { volumetricEff } : {}),
      };
    },
  };
}
