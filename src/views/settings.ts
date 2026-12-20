// Settings: language, theme, vehicle profiles, units, connection, alerts, about.
import { parseDecimal } from "../engine-settings";
import { validAlertRange } from "../alerts";
import { changeExportPrivacy, exportPrivacy, loadExportPrivacy, onPrivacyChange, privacyPending, privacySaving } from "../privacy";
import { linkSettingsSection } from "./link-optimization";
import { fmtNum, getLang, LANGS, t, type Lang } from "../i18n";
import { openSafetyNotice } from "./safety";
import { emit, isDemo, notSaving, on, state } from "../store";
import { applyTheme, getTheme, THEME_SWATCH, THEMES, type Theme } from "../theme";
import { baseUnitOf, busy, button, clear, confirmSheet, errorText, h, infoTip, section, toast, unitOf } from "../ui";
import { debugSection } from "./debug-mode";
import { debugOn, setDebugOn } from "../debuglog";
import { DEFAULT_ALERTS, STANDARD_PROFILE, newProfile, prefs, profile, replacePrefs, saveEngineSettings, savePrefs, saveProfile as updateProfile, setActiveProfile, setFuelRegion, type AlertRule, type FuelType, type Profile } from "../prefs";
import { engineInputs, focusEngineField } from "./engine-settings";
import { calibratedFills, resetCalibration } from "../trip";
import { changeLanguage, displayUnit, fromDisplay, languageLocked, saveUnits, toDisplay, UNIT_CHOICES, UNIT_PRESETS, units, type UnitPrefs } from "../units";
import { pidText } from "../i18n";
import { CURRENCY } from "../cost";
import { FUEL_REGIONS, FUELS, isFuelRegion, regionFuels } from "../fuels";
import { openUrl } from "@tauri-apps/plugin-opener";
import { active as activeJourney } from "../journey-live";
import { deleteProfile, isEmpty, profileData, type ProfileData } from "../profile-data";
import { api } from "../api";
import { canImportVehicleData } from "../recording-owner";

const REPO_URL = "https://github.com/samuvieceli/obd2-scanner";
let profileRenameSync = Promise.resolve();

function buildIdentity(): HTMLElement[] {
  const version = t("settings.version", { version: state.appVersion || "?" });
  const revision = import.meta.env.OBD2_BUILD_REVISION;
  const channel = t("settings.buildChannel", {
    channel: t(revision ? "settings.buildCI" : "settings.buildLocal"),
  });
  const revisionLabel = t("settings.buildRevision");
  const revisionText = revision || t("settings.buildUnknown");
  const text = `${version} · ${channel} · ${revisionLabel} ${revisionText}`;
  return [
    h("p", null, h("strong", null, t("app.name")), " — ", version),
    h(
      "div",
      { class: "row wrap" },
      h("span", null, channel, " · ", revisionLabel, " ", revision ? h("code", null, revision) : revisionText),
      button(t("settings.buildCopy"), async () => {
        try {
          await navigator.clipboard.writeText(text);
          toast(t("settings.buildCopied"), "ok");
        } catch {
          toast(t("terminal.copyFailed"), "error");
        }
      }),
    ),
  ];
}

function saveProfile(change: Partial<Profile>) {
  if (state.deletingProfile || (notSaving() && !isDemo())) {
    toast(t("carSave.importBlocked"), "info");
    return;
  }
  updateProfile(change);
}

function engineFields(p: Profile): HTMLElement[] {
  const m = p.fuelMethod;
  const demo = isDemo();
  const canEdit = () => !notSaving() && !state.deletingProfile && profile().id === p.id;
  const reset = (method: "map" | "maf") => {
    try { resetCalibration(method); }
    catch { toast(t("engine.saveFailed"), "error"); }
  };
  const fields = engineInputs(p, { disabled: !canEdit() });
  fields.displacement.id = "engine-displacement";
  const mapFills = calibratedFills("map");
  const out: HTMLElement[] = [
    h("div", { class: "kv-row" }, h("span", { class: "muted" }, t("profiles.method.label"), " ", infoTip(t("profiles.method.help"))), h("strong", null, t(`profiles.method.${m ?? "unknown"}`))),
    h("form", { onsubmit: (event: Event) => {
      event.preventDefault();
      if (canEdit()) {
        try {
          const change = fields.read();
          if (!change) return;
          saveEngineSettings(change, p.id);
          toast(t("engine.saved"), "ok");
        } catch {
          fields.reset();
          toast(t("engine.saveFailed"), "error");
        }
      }
    } },
      fields.node,
      h("div", { class: "row wrap calibration-row" },
        h("span", { class: "badge" }, t(demo ? "engine.demo" : p.volumetricEff === null ? "engine.missingEfficiency" : mapFills ? "engine.calibrated" : "engine.manual")),
        demo ? null : h("button", { class: "btn btn-secondary", type: "submit", disabled: !canEdit() }, t("engine.save")),
        demo ? null : button(t("engine.restore"), async () => {
          if (!canEdit()) return;
          const ok = await confirmSheet(t("engine.restoreConfirm"), { kind: "warning", okLabel: t("engine.restore"), cancelLabel: t("common.cancel") }).catch(() => false);
          if (ok && canEdit()) reset("map");
        }, "ghost", { type: "button", disabled: !canEdit() }),
      ),
    ),
  ];
  if (m === null) out.push(h("p", { class: "muted small" }, t("profiles.method.unknownHint")));
  if (m === "maf" && !demo) {
    const n = calibratedFills(m);
    out.push(
      h(
        "div",
        { class: "row wrap calibration-row" },
        h("span", { class: "muted" }, t(`profiles.correction.${m}`), " ", infoTip(t(`profiles.correction.${m}Help`))),
        h("strong", null, `${fmtNum(p.mafFactor * 100, 0)}%`),
        h("span", { class: `badge ${n ? "badge-ok" : ""}` }, n ? t("refuel.calibrated", { n }) : t("refuel.notCalibrated")),
        button(t("profiles.correction.reset"), () => {
          if (!canEdit()) {
            toast(t("carSave.importBlocked"), "info");
            return;
          }
          reset(m);
        }, "ghost", { disabled: !canEdit() }),
      ),
    );
  }
  return out;
}

/** Plain list of what deleting `p` takes with it. */
function removedItems(d: ProfileData): string {
  const lines = [
    [d.journeys.length, "journeys"], [d.drives, "drives"], [d.perf, "perf"], [d.fills, "fills"],
    [d.history.length, "history"], [d.links, "links"], [d.meters ? 1 : 0, "meters"],
  ] as const;
  const items = lines.filter(([n]) => n > 0).map(([n, key]) => `• ${t(`profiles.removeItems.${key}`, { n })}`);
  return items.join("\n");
}

function removeSummary(p: Profile, d: ProfileData): string {
  return [t("profiles.removeQuestion", { name: p.name }), removedItems(d), t("profiles.removeNoUndo")].join("\n\n");
}

/** Vehicle profiles: one per car, with the data used by the calculations. */
function profilesSection(offs: (() => void)[]): HTMLElement {
  const box = h("div");
  const render = () => {
    clear(box);
    const p = profile();
    const all = prefs().profiles;
    // With a car connected the profile is that car's (or the demo's): fixed
    // until disconnecting, so its data cannot land in another profile.
    const locked = state.connection !== "disconnected";
    const picker = h(
      "select",
      {
        id: "profile-pick",
        disabled: locked,
        onchange: (e: Event) => {
          if (state.deletingProfile || state.connection !== "disconnected") return;
          // Another car: a half-confirmed removal must not carry over to it.
          removeArmed = false;
          setActiveProfile((e.target as HTMLSelectElement).value);
          render();
        },
      },
      all.map((x) => h("option", { value: x.id, selected: x.id === p.id }, x.name)),
    );
    box.append(
      h("p", { class: "muted small" }, t("profiles.intro")),
      locked ? h("p", { class: "muted small" }, t("carSave.pickerLocked")) : "",
      h(
        "div",
        { class: "row" },
        h("label", { class: "field grow", for: "profile-pick" }, h("span", null, t("profiles.active")), picker),
        locked ? null : button(t("profiles.add"), () => {
          if (state.deletingProfile || state.connection !== "disconnected") return;
          const created = newProfile(t("profiles.newName", { n: all.length + 1 }));
          try {
            replacePrefs({ ...prefs(), profiles: [...all, created], activeProfile: created.id });
            emit("profile");
          } catch {
            toast(t("engine.saveFailed"), "error");
            return;
          }
          render();
        }, "secondary"),
        all.length > 1 && !locked
          ? button(t("profiles.remove"), async (event) => {
              // A plain confirm() would block the app window: ask by double click instead.
              if (!removeArmed) {
                removeArmed = true;
                toast(t("profiles.removeConfirm", { name: p.name }), "info");
                window.clearTimeout(removeTimer);
                removeTimer = window.setTimeout(() => (removeArmed = false), 4000);
                return;
              }
              removeArmed = false;
              window.clearTimeout(removeTimer);
              await busy(event.currentTarget as HTMLButtonElement, async () => {
                if (state.connection !== "disconnected" || state.deletingProfile) return;
                if (activeJourney?.meta.profileId === p.id) {
                  toast(t("profiles.removeTripOpen"), "info");
                  return;
                }
                // Everything this car owns goes with it: nothing is left without a car.
                state.deletingProfile = true;
                try {
                  const data = await profileData(p).catch(() => null);
                  if (profile().id !== p.id) return;
                  if (!data) {
                    toast(t("profiles.removeListFailed"), "error");
                    return;
                  }
                  if (!isEmpty(data) && !(await confirmSheet(removeSummary(p, data), {
                    title: t("profiles.removeTitle"),
                    kind: "warning",
                    okLabel: t("profiles.removeAll"),
                    cancelLabel: t("common.cancel"),
                  }).catch(() => false))) return;
                  if (profile().id !== p.id || state.connection !== "disconnected") return;
                  let cancelled = false;
                  let partial = "";
                  const deleted = await deleteProfile(p, data, {
                    reconfirm: async (latest) => {
                      const ok = await confirmSheet(removeSummary(p, latest), {
                        title: t("profiles.removeChanged"), kind: "warning",
                        okLabel: t("profiles.removeAll"), cancelLabel: t("common.cancel"),
                      });
                      cancelled = !ok || profile().id !== p.id || state.connection !== "disconnected";
                      return !cancelled;
                    },
                    nativeFailure: (error) => { partial = errorText(error); },
                    partial: (done, pending) => {
                      partial = t("profiles.removePartial", { items: removedItems(done), pending });
                    },
                  });
                  if (!deleted) {
                    if (cancelled) return;
                    if (partial) {
                      emit("history");
                      await confirmSheet(partial, { title: t("profiles.removeFailed"), kind: "warning", okLabel: t("common.close") });
                    } else toast(t("profiles.removeFailed"), "error");
                    return;
                  }
                  const recording = await api.recordingStatus().catch(() => undefined);
                  if (recording) {
                    state.recording = recording;
                    emit("recording");
                  }
                  toast(t("profiles.removed", { name: p.name }), "ok");
                  emit("history");
                  emit("profile");
                  render();
                } finally {
                  state.deletingProfile = false;
                }
              });
            }, "ghost")
          : null,
      ),
      h(
        "label",
        { class: "field" },
        h("span", null, t("profiles.name")),
        h("input", {
          type: "text",
          value: p.name,
          disabled: p.id === STANDARD_PROFILE || !canImportVehicleData(),
          maxlength: 40,
          onchange: (e: Event) => {
            const input = e.target as HTMLInputElement;
            const name = input.value.trim();
            if (name && canImportVehicleData() && profile().id === p.id && p.id !== STANDARD_PROFILE) {
              const current = prefs();
              try {
                replacePrefs({ ...current, profiles: current.profiles.map((item) => item.id === p.id ? { ...item, name } : item) });
              } catch (error) {
                toast(errorText(error), "error");
                render();
                return;
              }
              profileRenameSync = profileRenameSync.then(() => api.historyRenameProfile({ profileId: p.id, profileName: name, vin: p.vin, timeZone: null, demo: false }))
                .catch((error) => toast(errorText(error), "error"));
              emit("profile");
              render();
            } else {
              input.value = p.name;
            }
          },
        }),
      ),
      h(
        "div",
        { class: "kv-row vin-row" },
        h("span", { class: "muted" }, t("profiles.vin"), " ", infoTip(t("profiles.vinHelp"))),
        h("span", { class: "mono" }, p.vin ?? t("profiles.vinUnknown")),
      ),
      h(
        "label",
        { class: "field" },
        h("span", null, t("settings.fuelRegion"), " ", infoTip(t("settings.fuelRegionHelp"))),
        h(
          "select",
          {
            onchange: (e: Event) => {
              if (state.deletingProfile || (notSaving() && !isDemo())) {
                toast(t("carSave.importBlocked"), "info");
                render();
                return;
              }
              const v = (e.target as HTMLSelectElement).value;
              if (!isFuelRegion(v)) return;
              setFuelRegion(v);
              emit("profile");
              emit("trip");
            },
          },
          FUEL_REGIONS.map((r) => h("option", { value: r, selected: r === prefs().fuelRegion }, t(`settings.fuelRegions.${r}`))),
        ),
      ),
      h(
        "label",
        { class: "field" },
        h("span", null, t("settings.fuel")),
        h(
          "select",
          { onchange: (e: Event) => {
            if (state.deletingProfile || (notSaving() && !isDemo())) {
              toast(t("carSave.importBlocked"), "info");
              render();
              return;
            }
            saveProfile({ fuel: (e.target as HTMLSelectElement).value as FuelType });
            emit("profile");
          } },
          fuelChoices(p.fuel).map((f) => h("option", { value: f, selected: f === p.fuel }, t(`settings.fuels.${f}`))),
        ),
      ),
      ...engineFields(p),
    );
  };
  let removeArmed = false;
  let removeTimer = 0;
  offs.push(() => window.clearTimeout(removeTimer));
  render();
  // Only connecting or disconnecting changes the lock: no re-render (and lost
  // typing) on the other connection news.
  let wasLocked = state.connection !== "disconnected";
  offs.push(on("profile", () => {
    removeArmed = false;
    window.clearTimeout(removeTimer);
    render();
  }), on("fuel-source", render), on("car-save", render), on("connection", () => {
    const now = state.connection !== "disconnected";
    if (now !== wasLocked) render();
    wasLocked = now;
  }));
  return section(t("profiles.title"), box);
}

function unitsSection(offs: (() => void)[]): HTMLElement {
  const presets = Object.keys(UNIT_PRESETS) as (keyof typeof UNIT_PRESETS)[];
  const presetBtns = new Map<keyof typeof UNIT_PRESETS, HTMLButtonElement>();
  const selects = new Map<keyof UnitPrefs, HTMLSelectElement>();

  const sync = () => {
    const u = units();
    const presetOf = presets.find((k) => (Object.keys(u) as (keyof UnitPrefs)[]).every((q) => UNIT_PRESETS[k][q] === u[q]));
    for (const [k, btn] of presetBtns) {
      const active = presetOf === k;
      btn.setAttribute("aria-checked", String(active));
      btn.tabIndex = active ? 0 : -1;
      btn.className = `btn ${active ? "btn-primary" : "btn-secondary"}`;
    }
    for (const [q, sel] of selects) sel.value = u[q];
  };

  const presetRow = h(
    "div",
    {
      class: "row wrap",
      role: "radiogroup",
      "aria-label": t("units.presets"),
      onkeydown: (e: KeyboardEvent) => {
        const current = presets.find((k) => presetBtns.get(k)?.getAttribute("aria-checked") === "true") ?? presets[0];
        const idx = presets.indexOf(current);
        let nextIdx = -1;
        if (e.key === "ArrowRight" || e.key === "ArrowDown") nextIdx = (idx + 1) % presets.length;
        else if (e.key === "ArrowLeft" || e.key === "ArrowUp") nextIdx = (idx - 1 + presets.length) % presets.length;
        else if (e.key === "Home") nextIdx = 0;
        else if (e.key === "End") nextIdx = presets.length - 1;
        if (nextIdx < 0) return;
        e.preventDefault();
        const k = presets[nextIdx];
        saveUnits(UNIT_PRESETS[k]);
        sync();
        presetBtns.get(k)?.focus();
      },
    },
    presets.map((k) => {
      const btn = h(
        "button",
        {
          type: "button",
          role: "radio",
          onclick: () => {
            saveUnits(UNIT_PRESETS[k]);
            sync();
          },
        },
        t(`units.preset.${k}`),
      );
      presetBtns.set(k, btn);
      return btn;
    }),
  );

  const u = units();
  const grid = h(
    "div",
    { class: "unit-grid" },
    (Object.keys(UNIT_CHOICES) as (keyof UnitPrefs)[]).map((q) => {
      const sel = h(
        "select",
        {
          onchange: (e: Event) => {
            saveUnits({ [q]: (e.target as HTMLSelectElement).value } as Partial<UnitPrefs>);
            sync();
          },
        },
        (UNIT_CHOICES[q] as string[]).map((c) => h("option", { value: c, selected: c === u[q] }, t(`units.names.${c}`))),
      );
      selects.set(q, sel);
      return h("label", { class: "field" }, h("span", null, t(`units.${q}`)), sel);
    }),
  );

  sync();
  offs.push(on("units", sync));
  return section(t("units.title"), h("p", { class: "muted small" }, t("units.intro")), presetRow, grid, h("p", { class: "muted small" }, t("units.note")));
}

/** Global export privacy preference (persisted in backend config.json). */
function privacySection(offs: (() => void)[]): HTMLElement {
  const body = h("div");
  let confirming = false;

  const choose = async (next: "private" | "full") => {
    if (confirming || privacySaving() || (!privacyPending() && next === exportPrivacy())) return;
    confirming = true;
    render();
    try {
      if (next === "full" && !(await confirmSheet(t("ai.fullConfirm"), { title: t("ai.privacyTitle"), kind: "warning", okLabel: t("ai.fullAccept"), cancelLabel: t("common.cancel") }))) return;
      await changeExportPrivacy(next);
      if (privacyPending()) toast(t("ai.privacyPending"), "error");
    } catch (e) {
      toast(errorText(e), "error");
    } finally {
      confirming = false;
      render();
    }
  };

  const radio = (value: "private" | "full", label: string, help: string) =>
    h(
      "label",
      { class: "check" },
      h("input", {
        type: "radio",
        name: "app-privacy",
        checked: exportPrivacy() === value,
        disabled: confirming || privacySaving() || privacyPending(),
        onchange: () => void choose(value),
      }),
      h("span", null, label),
      infoTip(help),
    );

  const render = () => {
    clear(body);
    body.append(
      radio("private", t("ai.privacyPrivate"), t("ai.privacyPrivateHelp")),
      radio("full", t("ai.privacyFull"), t("ai.privacyFullHelp")),
    );
    if (privacyPending()) body.append(
      h("p", { class: "alert", role: "alert" }, t("ai.privacyPending")),
      button(t("ai.privacyPrivate"), () => void choose("private"), "secondary", { disabled: confirming || privacySaving() }),
    );
  };

  offs.push(onPrivacyChange(render));
  render();
  void loadExportPrivacy();

  return section(t("ai.privacyTitle"), body);
}

function connectionSection(offs: (() => void)[]): HTMLElement {
  const locked = () => notSaving() || state.deletingProfile;
  const input = h("input", {
    type: "checkbox",
    checked: prefs().autoReconnect,
    disabled: locked(),
    onchange: () => {
      if (locked()) {
        input.checked = prefs().autoReconnect;
        toast(t("carSave.importBlocked"), "info");
        return;
      }
      savePrefs({ autoReconnect: input.checked });
    },
  });
  const sync = () => {
    input.checked = prefs().autoReconnect;
    input.disabled = locked();
  };
  offs.push(on("connection", sync), on("car-save", sync));
  return section(
    t("settings.connection"),
    h(
      "label",
      { class: "check" },
      input,
      h("span", null, t("link.autoReconnect")),
      infoTip(t("link.autoReconnectHelp")),
    ),
  );
}

/**
 * The fuels offered for a car: "auto", those of the chosen region and, so a
 * saved choice is never lost, the car's own fuel when it is from another one.
 */
function fuelChoices(current: FuelType): FuelType[] {
  const list: FuelType[] = ["auto", ...regionFuels(prefs().fuelRegion)];
  return list.includes(current) ? list : [...list, current];
}

const capitalize = (s: string) => s.charAt(0).toUpperCase() + s.slice(1);

/** Pump prices of the region's fuels, for the trip cost and the gasoline × ethanol comparison. */
function pricesSection(offs: (() => void)[]): HTMLElement {
  const box = h("div", { class: "row wrap" });
  const render = () => {
    clear(box);
    // Prices are kept per litre and shown per the chosen volume (litre or gallon).
    const perVolume = toDisplay("L", 1);
    const unit = `${CURRENCY[prefs().fuelRegion]}/${displayUnit("L")}`;
    // A fuel not sold in its region (Brazilian E0) uses another one's price.
    for (const k of regionFuels(prefs().fuelRegion).filter((id) => !FUELS[id].priceAs)) {
      const displayPrice = () => {
        const current = prefs().fuelPrices[k];
        return current ? String(Math.round((current / perVolume) * 1000) / 1000) : "";
      };
      box.append(
        h(
          "label",
          { class: "field" },
          h("span", null, capitalize(t("cost.priceOf", { fuel: t(`settings.fuelShort.${k}`), unit }))),
          h("input", {
            type: "text",
            inputmode: "decimal",
            placeholder: t("cost.pricePlaceholder"),
            value: displayPrice(),
            onchange: (e: Event) => {
              const input = e.target as HTMLInputElement;
              const raw = input.value.trim();
              const v = raw === "" ? null : parseDecimal(raw) * perVolume;
              if (v !== null && !(v > 0 && v <= 100)) {
                input.value = displayPrice();
                toast(t("cost.invalidPrice", { max: fmtNum(Math.floor(100000 / perVolume) / 1000, 3) }), "error");
                return;
              }
              const current = prefs();
              try {
                replacePrefs({ ...current, fuelPrices: { ...current.fuelPrices, [k]: v } });
              } catch {
                input.value = displayPrice();
                toast(t("engine.saveFailed"), "error");
                return;
              }
              input.value = displayPrice();
              emit("trip");
            },
          }),
        ),
      );
    }
  };
  render();
  offs.push(on("units", render), on("profile", render));
  return section(t("cost.title"), h("p", { class: "muted small" }, t("cost.help")), box);
}

function alertsSection(offs: (() => void)[]): HTMLElement {
  const list = h("div", { class: "alert-rules" });
  const render = () => {
    clear(list);
    const rules = profile().alerts;
    const canChangeList = () => {
      if (!state.deletingProfile && !notSaving()) return true;
      toast(t("carSave.importBlocked"), "info");
      return false;
    };
    const update = (i: number, change: Partial<AlertRule>) => {
      if (state.deletingProfile || (notSaving() && !isDemo())) {
        toast(t("carSave.importBlocked"), "info");
        render();
        return;
      }
      // From the saved rules, not the ones drawn: two edits in a row (the
      // upper then the lower limit) must both be kept.
      const next = profile().alerts.map((r, j) => (j === i ? { ...r, ...change } : r));
      saveProfile({ alerts: next });
    };
    // Limits are stored in metric units and shown in the user's units.
    const limit = (i: number, which: "below" | "above", v: number | null) => {
      const base = baseUnitOf(rules[i].key);
      const formatStored = (val: number | null) => (val === null ? "" : String(Number(toDisplay(base, val).toFixed(2))));
      return h("input", {
        type: "number",
        step: "any",
        value: formatStored(v),
        placeholder: "—",
        "aria-label": `${pidText(rules[i].key).name}: ${t(`settings.alert${which === "below" ? "Below" : "Above"}`)}`,
        onchange: (e: Event) => {
          const input = e.target as HTMLInputElement;
          const raw = input.value.trim().replace(",", ".");
          const n = Number(raw);
          const cur = profile().alerts[i];
          // Ignore what is not a number instead of saving it as a limit.
          if (input.validity?.badInput || (raw !== "" && !Number.isFinite(n))) {
            input.value = formatStored(cur?.[which] ?? null);
            return;
          }
          const nextVal = raw === "" ? null : fromDisplay(base, n);
          const nextBelow = which === "below" ? nextVal : cur?.below ?? null;
          const nextAbove = which === "above" ? nextVal : cur?.above ?? null;
          if (!validAlertRange(rules[i].key, nextBelow, nextAbove)) {
            input.value = formatStored(cur?.[which] ?? null);
            toast(t("settings.alertRangeInvalid"), "error");
            return;
          }
          update(i, { [which]: nextVal });
        },
      });
    };
    list.append(
      h(
        "div",
        { class: "table-wrap" },
        h(
        "table",
        { class: "table" },
        h(
          "thead",
          null,
          h("tr", null, h("th", null, t("settings.alertParam")), h("th", null, t("settings.alertBelow")), h("th", null, t("settings.alertAbove")), h("th", null, t("settings.alertOn")), h("th", null, "")),
        ),
        h(
          "tbody",
          null,
          rules.map((r, i) =>
            h(
              "tr",
              null,
              h("td", null, pidText(r.key).name, unitOf(r.key) ? h("span", { class: "muted small" }, ` (${unitOf(r.key)})`) : null),
              h("td", null, limit(i, "below", r.below)),
              h("td", null, limit(i, "above", r.above)),
              h(
                "td",
                null,
                h("input", {
                  type: "checkbox",
                  checked: r.enabled,
                  "aria-label": `${pidText(r.key).name}: ${t("settings.alertOn")}`,
                  onchange: (e: Event) => update(i, { enabled: (e.target as HTMLInputElement).checked }),
                }),
              ),
              h(
                "td",
                null,
                button(t("settings.alertRemove"), () => {
                  if (!canChangeList()) return;
                  // From the saved rules: limits edited since the table was drawn stay.
                  saveProfile({ alerts: profile().alerts.filter((_, j) => j !== i) });
                  render();
                }, "ghost"),
              ),
            ),
          ),
        ),
      ),
      ),
    );
    const used = new Set(rules.map((r) => r.key));
    const add = h(
      "select",
      { "aria-label": t("settings.alertAdd") },
      state.catalog.filter((m) => !used.has(m.key)).map((m) => h("option", { value: m.key }, pidText(m.key).name)),
    );
    list.append(
      h(
        "div",
        { class: "row" },
        add,
        button(t("settings.alertAdd"), () => {
          if (!canChangeList() || !add.value) return;
          saveProfile({ alerts: [...profile().alerts, { key: add.value, below: null, above: null, enabled: true }] });
          render();
        }, "secondary"),
        button(t("settings.alertDefaults"), () => {
          if (!canChangeList()) return;
          saveProfile({ alerts: structuredClone(DEFAULT_ALERTS) });
          render();
        }, "ghost"),
      ),
    );
  };
  render();
  offs.push(on("profile", render), on("units", render));
  const p = prefs();
  const check = (label: string, value: boolean, set: (v: boolean) => void) =>
    h(
      "label",
      { class: "check" },
      h("input", {
        type: "checkbox",
        checked: value,
        onchange: (e: Event) => {
          const input = e.target as HTMLInputElement;
          if (state.deletingProfile || (notSaving() && !isDemo())) {
            input.checked = !input.checked;
            toast(t("carSave.importBlocked"), "info");
            return;
          }
          set(input.checked);
        },
      }),
      h("span", null, label),
    );
  return section(
    t("settings.alerts"),
    h("p", { class: "muted small" }, t("settings.alertsIntro")),
    check(t("settings.alertsEnabled"), p.alertsEnabled, (v) => savePrefs({ alertsEnabled: v })),
    check(t("settings.alertSound"), p.alertSound, (v) => savePrefs({ alertSound: v })),
    list,
  );
}

function developerSection(offs: (() => void)[]): HTMLElement {
  const wrap = h("div", null);
  let innerOffs: (() => void)[] = [];
  const disposeInner = () => {
    innerOffs.forEach((f) => f());
    innerOffs = [];
  };
  offs.push(disposeInner);
  const toggle = h("input", {
    type: "checkbox",
    checked: prefs().developerMode,
    onchange: () => {
      const next = toggle.checked;
      if (!next && debugOn()) {
        toggle.disabled = true;
        void api.debugSet(false).then(() => {
          setDebugOn(false);
          savePrefs({ developerMode: false });
          emit("prefs");
          emit("history");
          render();
        }).catch((e) => {
          toggle.checked = prefs().developerMode;
          toast(errorText(e), "error");
        }).finally(() => {
          toggle.disabled = false;
        });
        return;
      }
      savePrefs({ developerMode: next });
      emit("prefs");
      render();
    },
  });
  function render() {
    disposeInner();
    clear(wrap);
    wrap.append(
      section(
        t("settings.developerMode"),
        h(
          "label",
          { class: "check" },
          toggle,
          h("span", null, t("settings.developerMode")),
        ),
        h("p", { class: "muted small" }, t("settings.developerModeHelp")),
      ),
    );
    if (prefs().developerMode) {
      wrap.append(debugSection(innerOffs));
    }
  }
  render();
  return wrap;
}

export function mount(root: HTMLElement) {
  const offs: (() => void)[] = [];
  const page = h("div", { class: "page" });
  root.append(page);
  focusEngineField(page);
  const lang = h(
    "select",
    {
      disabled: languageLocked(),
      onchange: (e: Event) => {
        const sel = e.target as HTMLSelectElement;
        if (!changeLanguage(sel.value as Lang)) sel.value = getLang();
      },
    },
    LANGS.map((l) => h("option", { value: l.id, selected: l.id === getLang() }, l.label)),
  );
  const syncLang = () => {
    lang.disabled = languageLocked();
    lang.value = getLang();
  };
  offs.push(on("connection", syncLang), on("car-save", syncLang), on("recording", syncLang), on("test-state", syncLang));
  const swatch = (id: Theme) =>
    id === "system"
      ? [THEME_SWATCH.light[0], THEME_SWATCH.light[2], THEME_SWATCH.dark[0], THEME_SWATCH.dark[2]]
      : THEME_SWATCH[id];
  const cards: HTMLButtonElement[] = [];
  const syncThemes = () => {
    const active = getTheme();
    THEMES.forEach((id, i) => {
      const checked = id === active;
      cards[i].setAttribute("aria-checked", String(checked));
      cards[i].tabIndex = checked ? 0 : -1;
    });
  };
  const selectTheme = (id: Theme, focus = false) => {
    applyTheme(id, !isDemo());
    syncThemes();
    if (focus) cards[THEMES.indexOf(id)]?.focus();
  };
  const theme = h(
    "div",
    {
      class: "theme-grid",
      role: "radiogroup",
      "aria-label": t("settings.theme"),
      onkeydown: (e: KeyboardEvent) => {
        const idx = Math.max(0, THEMES.indexOf(getTheme()));
        let nextIdx = -1;
        if (e.key === "ArrowRight" || e.key === "ArrowDown") nextIdx = (idx + 1) % THEMES.length;
        else if (e.key === "ArrowLeft" || e.key === "ArrowUp") nextIdx = (idx - 1 + THEMES.length) % THEMES.length;
        else if (e.key === "Home") nextIdx = 0;
        else if (e.key === "End") nextIdx = THEMES.length - 1;
        if (nextIdx < 0) return;
        e.preventDefault();
        selectTheme(THEMES[nextIdx], true);
      },
    },
    THEMES.map((id) => {
      const card = h(
        "button",
        {
          type: "button",
          role: "radio",
          class: "theme-card",
          onclick: () => selectTheme(id),
        },
        h("span", { class: "swatch", "aria-hidden": "true" }, swatch(id).map((c) => h("span", { style: `background:${c}` }))),
        h("strong", null, t(`settings.themes.${id}.name`)),
        h("small", null, t(`settings.themes.${id}.desc`)),
      );
      cards.push(card);
      return card;
    }),
  );
  syncThemes();
  window.addEventListener("themechange", syncThemes);
  offs.push(() => window.removeEventListener("themechange", syncThemes));
  page.append(
    h("h1", null, t("settings.title")),
    section(
      t("settings.appearance"),
      h("label", { class: "field" }, h("span", null, t("settings.language")), lang),
      h("p", { class: "muted small" }, t("settings.languageHelp")),
      h("div", { class: "field" }, h("span", { class: "label" }, t("settings.theme")), theme),
    ),
    profilesSection(offs),
    unitsSection(offs),
    connectionSection(offs),
    linkSettingsSection(offs),
    pricesSection(offs),
    alertsSection(offs),
    ...(isDemo() ? [] : [privacySection(offs), developerSection(offs)]),
    section(
      t("settings.about"),
      buildIdentity(),
      state.portableData ? h("p", null, t("settings.portable", { folder: state.portableData })) : null,
      h("p", null, t("settings.aboutText")),
      h(
        "p",
        { class: "row" },
        h("a", { class: "btn btn-secondary", href: "#/docs" }, t("settings.openDocs")),
        button(t("safety.review"), () => openSafetyNotice(true), "secondary"),
      ),
      h(
        "p",
        { class: "muted small" },
        `${t("settings.source")}: `,
        h(
          "a",
          {
            href: REPO_URL,
            onclick: (e: Event) => {
              e.preventDefault();
              openUrl(REPO_URL).catch(() => undefined);
            },
          },
          "github.com/samuvieceli/obd2-scanner",
        ),
      ),
    ),
  );
  // Index of the blocks below: this page is long, so each title becomes a jump.
  const titles = [...page.querySelectorAll<HTMLElement>(":scope > section > h2")];
  titles.forEach((el, n) => (el.parentElement!.id = `settings-block-${n}`));
  page.querySelector("h1")?.after(
    h(
      "nav",
      { class: "chips settings-index", "aria-label": t("settings.jump") },
      titles.map((el) =>
        h("button", { type: "button", class: "chip", onclick: () => el.parentElement!.scrollIntoView({ block: "start" }) }, el.textContent ?? ""),
      ),
    ),
  );
  return () => offs.forEach((f) => f());
}
