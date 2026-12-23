import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { activeAlerts } from "./alerts";
import type { Finding } from "./api";
import { t } from "./i18n";
import { pushFrame, resetDisplayedReadings, state } from "./store";
import { findingsNote } from "./views/findings";

const at = (seconds: number) => pushFrame({ t_ms: seconds * 1000, values: { rpm: 800 }, missing: [], deferred: [], rate_hz: 1 });
const finding = (severity: Finding["severity"]) => ({ id: "overheat", severity, values: {} }) as unknown as Finding;

describe("note of the data interpretation box", () => {
  beforeEach(resetDisplayedReadings);
  afterEach(() => {
    activeAlerts.clear();
    resetDisplayedReadings();
  });

  it("asks to start reading when there is no reading", () => {
    expect(findingsNote([])).toBe(t("dashboard.findingsEmpty"));
  });

  it("says it is still checking before the checks had time, then that all is normal", () => {
    at(100);
    expect(findingsNote([])).toBe(t("dashboard.findingsWaiting"));
    at(129);
    expect(findingsNote([])).toBe(t("dashboard.findingsWaiting"));
    at(130);
    expect(findingsNote([])).toBe(t("dashboard.findingsNormal"));
  });

  it("never says all is normal while an alert is active", () => {
    at(100);
    at(200);
    activeAlerts.add("coolant_temp");
    expect(findingsNote([])).toContain(t("pids.coolant_temp.name"));
    expect(findingsNote([finding("info")])).toContain(t("pids.coolant_temp.name"));
    expect(state.latest.rpm).toBe(800);
  });

  it("stays silent when a finding already explains the problem", () => {
    at(100);
    activeAlerts.add("coolant_temp");
    expect(findingsNote([finding("critical")])).toBe("");
    activeAlerts.clear();
    expect(findingsNote([finding("info")])).toBe("");
  });
});
