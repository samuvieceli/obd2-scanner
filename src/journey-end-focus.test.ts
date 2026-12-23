// @vitest-environment happy-dom
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { emit } from "./store";
import { profile } from "./prefs";
import { t } from "./i18n";
import { listJourneys, loadLog, type JourneyMeta } from "./journey-store";
import { mount } from "./views/journey";

const meta: JourneyMeta = {
  id: "T1", profileId: "A", name: "T1", fuelRegion: "br", note: "", startedAt: 1000, fuel: "auto", source: "live",
  method: "pid", calibrated: true, distanceKm: 1, runningS: 60,
};
const log = { keys: ["speed", "rpm"], rows: Array.from({ length: 61 }, (_, i) => [i, 6, 90, 1800]) };
let running: object | null = null;
const endJourney = vi.fn();

vi.mock("./journey-store", () => ({
  listJourneys: vi.fn(), loadLog: vi.fn(), saveJourney: vi.fn(), deleteJourney: vi.fn(),
}));
vi.mock("./journey-live", () => ({
  get active() { return running; },
  recovery: { pending: [] }, finalSavePending: () => false,
  activeTotals: () => null, canReadTrip: () => true, endJourney: (...a: unknown[]) => endJourney(...a),
  noteFuelMethod: () => {}, setJourneyTotals: () => {}, startJourney: () => {}, tripProfileMatches: () => profile().id === meta.profileId,
}));

const settle = () => new Promise((resolve) => setTimeout(resolve, 0));
let dispose: () => void;
beforeEach(async () => {
  vi.clearAllMocks();
  profile().id = "A";
  running = { meta: { ...meta, active: true } };
  vi.mocked(listJourneys).mockResolvedValue([meta]);
  vi.mocked(loadLog).mockResolvedValue(log);
  endJourney.mockImplementation(async () => {
    running = null;
    return { saved: true, meta, log };
  });
  dispose = mount(document.body);
  await settle();
});
afterEach(() => {
  emit("profile");
  dispose();
  document.body.replaceChildren();
});

const endButton = () => Array.from(document.querySelectorAll("button")).find((b) => b.textContent === t("journey.end"));

it("moves focus to the analysis title after the user ends a trip", async () => {
  endButton()!.click();
  await settle();
  await settle();
  const title = document.querySelector("h2[data-focus-id='journey-analysis-title']");
  expect(title?.textContent).toBe(t("journey.analysisTitle"));
  expect(document.activeElement).toBe(title);
});

it("shows the numbers of the ended trip at the top, before the start button, and not before ending", async () => {
  expect(document.querySelector(".journey-ended")).toBeNull();
  endButton()!.click();
  await settle();
  await settle();
  const box = document.querySelector(".journey-ended")!;
  expect(box.textContent).toContain(t("journey.endedTitle"));
  for (const id of ["distance", "running", "fuel", "economy"]) expect(box.textContent).toContain(t(`journey.facts.${id}`));
  expect(box.textContent).not.toContain(t("journey.facts.maxSpeed"));
  const start = Array.from(document.querySelectorAll("button")).find((b) => b.textContent === t("journey.start"))!;
  expect(box.compareDocumentPosition(start) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  // Another car: the numbers are not its own.
  profile().id = "B";
  emit("profile");
  expect(document.querySelector(".journey-ended")).toBeNull();
});

it("shows no numbers for a trip too short to keep", async () => {
  endJourney.mockImplementation(async () => {
    running = null;
    return null;
  });
  endButton()!.click();
  await settle();
  await settle();
  expect(document.querySelector(".journey-ended")).toBeNull();
});

it("does not take focus if the profile changed while the trip was ending", async () => {
  endJourney.mockImplementation(async () => {
    running = null;
    profile().id = "B";
    return { saved: true, meta, log };
  });
  endButton()!.click();
  await settle();
  await settle();
  expect(document.activeElement?.getAttribute("data-focus-id")).not.toBe("journey-analysis-title");
});

it("hides live totals and finishing actions in another profile", async () => {
  profile().id = "B";
  emit("profile");
  expect(endButton()).toBeUndefined();
  expect(document.body.textContent).toContain(t("journey.profilePaused"));
  expect(document.querySelector(".journey-main textarea")).toBeNull();
  profile().id = "A";
  emit("profile");
  expect(endButton()).toBeDefined();
});
