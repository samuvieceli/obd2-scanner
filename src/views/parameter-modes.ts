import { readingContext } from "../reading-context";
import { api } from "../api";
import { getLang, pidText, t } from "../i18n";
import { mode06Result } from "../mode06";
import { adapterIsCan } from "../store";
import { busy, button, fmtValue, h, pidTip, unitOf } from "../ui";
import { fmtTest, monitorName, testName } from "./diagnostics";

export const PARAMETER_MODES = ["live", "freeze", "tests", "identity"] as const;
export type ParameterMode = typeof PARAMETER_MODES[number];

const twoDigits = (id: number) => id.toString(16).toUpperCase().padStart(2, "0");
const identityLabels: Record<number, string> = {
  0x02: "vehicle.vin",
  0x04: "vehicle.calibration",
  0x06: "dashboard.pickerCvn",
  0x0A: "vehicle.ecuName",
};

function table(rows: HTMLElement[]) {
  return h("div", { class: "table-scroll" }, h("table", { class: "table" }, h("tbody", null, rows)));
}

async function readMode(mode: Exclude<ParameterMode, "live">, connectionId: number, linkRevision: number) {
  if (mode === "freeze") {
    const result = await api.readFreezeParameters(getLang(), connectionId, linkRevision);
    if (!result.dtc) return h("p", { class: "muted" }, t("dtc.freezeFrameNone"));
    const rows = result.values.map(({ key, value }) => h("tr", null,
      h("th", { scope: "row" }, pidText(key).name, " ", pidTip(key)),
      h("td", { class: "num" }, `${fmtValue(key, value)} ${unitOf(key)}`),
    ));
    return h("div", null, h("p", null, result.dtc.code, " · ", result.dtc.description),
      rows.length ? table(rows) : h("p", { class: "muted" }, t("dashboard.pickerNoData")));
  }
  if (mode === "tests") {
    const tests = await api.readMode06(connectionId, linkRevision);
    if (!tests.length) return h("p", { class: "muted" }, t("mode06.none"));
    return table(tests.map((test) => h("tr", null,
      h("th", { scope: "row" }, monitorName(test), " · ", testName(test)),
      h("td", { class: "num" }, fmtTest(test, test.value)),
      h("td", null, t(`mode06.${mode06Result(test)}`)),
    )));
  }
  const items = await api.readVehicleParameters(connectionId, linkRevision);
  if (!items.length) return h("p", { class: "muted" }, t("dashboard.pickerNoData"));
  return table(items.map(([id, value]) => h("tr", null,
    h("th", { scope: "row" }, `09 ${twoDigits(id)}`, identityLabels[id] ? ` · ${t(identityLabels[id])}` : ""),
    h("td", null, value),
  )));
}

export function diagnosticParameterMode(mode: Exclude<ParameterMode, "live">): HTMLElement {
  if (mode === "tests" && !adapterIsCan()) return h("p", { class: "muted" }, t("mode06.onlyCan"));
  const results = h("div", { "aria-live": "polite" });
  const read = button(t("common.read"), async () => {
    const context = readingContext();
    if (!context.current()) return;
    const view = await busy(read, () => readMode(mode, context.connectionId, context.linkRevision));
    if (view && results.isConnected && context.current()) {
      results.replaceChildren(view);
    }
  });
  return h("div", { class: "parameter-mode" },
    h("div", { class: "row" }, read, h("p", { class: "muted small grow" }, t(`dashboard.pickerModeHelp.${mode}`))),
    results,
  );
}
