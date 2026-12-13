// "Manufacturer parameters" part of the dashboard's parameter picker: choose
// the car model, optionally show experimental parameters, tick parameters.
// The chosen ones join the live parameters like any other (cards, charts,
// recordings). Data and rules: ../maker.ts.
import { pidText, t } from "../i18n";
import { chooseMakerModel, makerExperimental, makerModels, makerOffered, makerYear, setMakerExperimental, suggestedModels, unconfirmedMakerGroups } from "../maker";
import { profile } from "../prefs";
import { adapterIsCan, isLiveAvailable, isSupported, notSaving, state, supportStatus } from "../store";
import { button, h, pidMatches, pidPickerText } from "../ui";

/** Re-rendered by the dashboard picker; `apply` saves the live keys. */
export function makerPicker(
  query: string,
  apply: (keys: string[]) => void,
  showUnconfirmed: boolean,
  check: () => void,
  checking: { done: number; total: number } | null,
): HTMLElement {
  const box = h("div", { class: "maker-picker" });
  const models = makerModels();
  if (!models.length) return box;
  const chosen = profile().makerModel ?? "";
  const suggested = suggestedModels();
  const ordered = [...suggested, ...models.filter((m) => !suggested.includes(m))];

  const locked = notSaving() || state.deletingProfile;
  const select = h(
    "select",
    {
      "aria-label": t("maker.model"),
      disabled: locked,
      onchange: (e: Event) => void chooseMakerModel((e.target as HTMLSelectElement).value || null),
    },
    h("option", { value: "", selected: !chosen }, t("maker.none")),
    ordered.map((m) =>
      h("option", { value: m.id, selected: m.id === chosen }, `${m.make} ${m.model} (${t("maker.count", { verified: m.verified, total: m.params })})`),
    ),
  );
  box.append(
    h("h3", null, t("maker.title")),
    h("p", { class: "muted small" }, t("maker.intro")),
    h("label", { class: "row" }, h("span", null, t("maker.model")), select),
  );
  if (suggested.length) box.append(h("p", { class: "muted small" }, t("maker.suggested", { make: suggested[0].make })));
  if (!chosen) return box;
  const year = makerYear();
  const required = models.find((model) => model.id === chosen)?.required_years;
  if (required?.length) {
    box.append(h("p", { class: "muted small" }, t("maker.requiredYears", { years: required.join(" / ") })));
    if (year === null || !required.includes(year)) return box;
  }

  if (!adapterIsCan()) {
    box.append(h("p", { class: "maker-warn small" }, t("maker.needsCan")));
    return box;
  }
  box.append(
    h(
      "label",
      { class: "check" },
      h("input", {
        type: "checkbox",
        checked: makerExperimental(),
        disabled: locked,
        onchange: (e: Event) => setMakerExperimental((e.target as HTMLInputElement).checked),
      }),
      h("span", null, t("maker.experimental")),
    ),
    h("p", { class: "muted small" }, t("maker.source"), " ", t("maker.slower")),
    // The model year decides which requests apply and what is confirmed.
    h("p", { class: "muted small" }, year ? t("maker.year", { year: String(year) }) : t("maker.yearUnknown")),
  );
  if (checking || unconfirmedMakerGroups([...state.maker.values()]).length) {
    box.append(
      h("div", { class: "row" },
        button(t(checking ? "common.cancel" : "dashboard.pickerCheckMaker"), check, "secondary"),
        checking ? h("span", { class: "muted small", role: "status", "data-maker-check": "" }, t("dashboard.pickerCheckProgress", checking)) : "",
      ),
    );
  }

  // Grouped like OBDb groups them; filtered by the picker's search box.
  const params = [...state.maker.values()].filter(
    (p) => (isSupported(p.key) || state.liveKeys.includes(p.key) || showUnconfirmed && makerOffered(p))
      && pidMatches(p.key, query),
  );
  const groups = new Map<string, typeof params>();
  for (const p of params) groups.set(p.group, [...(groups.get(p.group) ?? []), p]);
  const list = h("div", { class: "maker-list pid-picker-list" });
  for (const [group, items] of groups) {
    const legend = t(`maker.group.${group}`);
    list.append(
      h(
        "fieldset",
        null,
        h("legend", null, legend.startsWith("maker.") ? group : legend),
        items.map((p) => {
          const checked = state.liveKeys.includes(p.key);
          const available = isLiveAvailable(p.key);
          return h(
            "label",
            { class: `check ${available || checked ? "" : "disabled"}`, title: [pidText(p.key).desc, pidText(p.key).note].filter(Boolean).join("\n") },
            h("input", {
              type: "checkbox",
              checked,
              disabled: !available && !checked,
              onchange: (e: Event) => {
                const on_ = (e.target as HTMLInputElement).checked;
                apply(on_ ? [...state.liveKeys, p.key] : state.liveKeys.filter((k) => k !== p.key));
              },
            }),
            pidPickerText(p.key),
            p.verified ? "" : h("span", { class: "badge badge-warn" }, t("maker.badge")),
            state.adapter && supportStatus(p.key) !== "supported"
              ? h("span", { class: "badge" }, t(available ? "dashboard.unconfirmed" : "dashboard.unavailable"))
              : "",
          );
        }),
      ),
    );
  }
  if (!params.length && !query.trim()) box.append(h("p", { class: "muted small" }, t("maker.noneShown")));
  box.append(list);
  return box;
}
