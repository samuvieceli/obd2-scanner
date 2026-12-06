import { eventLabel } from "../recording-events";
import { fmtNum, pidText, t } from "../i18n";
import { faultFreezeFrame, faultSamples } from "../playback-faults";
import { jumpToFault, type Playback } from "../playback";
import { button, fmtValue, h, unitOf } from "../ui";

export function faultPanel(p: Playback, index: number): HTMLElement {
  const event = p.faults[index];
  const samples = faultSamples(p.session, event);
  const freeze = faultFreezeFrame(p.session, event);
  const frozen = Array.isArray(freeze?.values)
    ? freeze.values.filter((v) => v && typeof v.key === "string" && Number.isFinite(v.value))
    : [];

  const nav = h("div", { class: "row wrap" },
    button(t("playback.previousFault"), () => jumpToFault(index - 1), "ghost", { disabled: index === 0 }),
    button(t("playback.nextFault"), () => jumpToFault(index + 1), "ghost", { disabled: index === p.faults.length - 1 }),
  );
  const valueText = (key: string, value: number) => [fmtValue(key, value), unitOf(key)].filter(Boolean).join(" ");
  const reading = (key: string, value: number, ageMs?: number) =>
    h("li", null, h("span", null, pidText(key).name), h("strong", null, valueText(key, value)),
      ageMs === undefined ? null : h("span", { class: "muted small" }, t("playback.sampleAge", { s: fmtNum(ageMs / 1000, 3) })));

  return h("section", { class: "playback-fault", "aria-label": t("playback.faultSensors") },
    h("div", { class: "row wrap" },
      h("h2", { class: "grow" }, t("playback.faultSensors")),
      nav,
    ),
    h("p", null, t("playback.faultAt", { event: eventLabel(event), s: fmtNum(event.t_ms / 1000, 3) })),
    h("p", { class: "muted small" }, t("playback.faultSamplesHelp")),
    samples.length ? h("ul", { class: "fault-readings" }, samples.map((s) => reading(s.key, s.value, s.ageMs))) : h("p", { class: "muted" }, t("playback.noSamplesAtFault")),
    frozen.length ? h("div", { class: "fault-freeze" },
      h("h3", null, t("playback.ecuFreeze", { code: event.code ?? "" })),
      h("ul", { class: "fault-readings" }, frozen.map((v) => reading(v.key, v.value))),
    ) : null,
  );
}
