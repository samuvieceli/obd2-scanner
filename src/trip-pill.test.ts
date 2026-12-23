// @vitest-environment happy-dom
import { afterEach, beforeEach, expect, it, vi } from "vitest";

const live = vi.hoisted(() => ({ takeResumedTrip: vi.fn((): number | null => null) }));
vi.mock("./journey-live", () => live);

import { setLang, t } from "./i18n";
import { state } from "./store";
import { noticeResumedTrip, tripPill } from "./trip-pill";

beforeEach(() => {
  setLang("pt-BR");
  document.body.replaceChildren();
});
afterEach(() => { state.journeyActive = false; });

it("shows the pill only during a trip, always the same link to the Trip screen", () => {
  expect(tripPill()).toBeNull();
  state.journeyActive = true;
  const pill = tripPill()!;
  expect(pill.textContent).toBe(t("status.trip"));
  expect(pill.getAttribute("href")).toBe("#/journey");
  expect(tripPill()).toBe(pill);
});

it("gives the way to a trip that goes on, and stays silent without one", () => {
  noticeResumedTrip();
  expect(document.body.textContent).toBe("");
  live.takeResumedTrip.mockReturnValueOnce(new Date(2026, 11, 23, 9, 5).getTime());
  noticeResumedTrip();
  expect(document.body.textContent).toContain("23/12, 09:05");
  [...document.querySelectorAll("button")].find((b) => b.textContent === t("journey.resumedOpen"))!.click();
  expect(location.hash).toBe("#/journey");
});
