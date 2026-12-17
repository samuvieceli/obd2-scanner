// @vitest-environment happy-dom
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { emit } from "./store";
import { prefs, profile } from "./prefs";
import { t } from "./i18n";
import { listJourneys, loadLog, saveJourney, type JourneyMeta } from "./journey-store";
import { mount } from "./views/journey";

vi.mock("./journey-store", () => ({
  listJourneys: vi.fn(), loadLog: vi.fn(), saveJourney: vi.fn(), deleteJourney: vi.fn(),
}));

let dispose: () => void;
const trip = (profileId: string, id: string): JourneyMeta => ({
  id, profileId, name: id, fuelRegion: id === "A1" ? "br" : "us", note: "", startedAt: 1000, fuel: "auto", source: "live",
  method: "pid", calibrated: true, distanceKm: 1, runningS: 60,
});
const settle = () => new Promise((resolve) => setTimeout(resolve, 0));
async function show() {
  dispose = mount(document.body);
  await settle();
}
beforeEach(async () => {
  vi.clearAllMocks();
  profile().id = "A";
  vi.mocked(listJourneys).mockResolvedValue([trip("A", "A1"), trip("A", "A2"), trip("B", "B1")]);
  vi.mocked(loadLog).mockResolvedValue({
    keys: ["speed", "rpm"], rows: Array.from({ length: 61 }, (_, i) => [i, 6, 90, 1800]),
  });
  await show();
});
afterEach(() => {
  emit("profile");
  dispose();
  document.body.replaceChildren();
});

async function openTrip() {
  document.querySelector<HTMLButtonElement>(".journey-list .linklike")!.click();
  await settle();
  expect(document.querySelector(".journey-trim")).toBeTruthy();
}

it("forgets the previous car's analysis after changing profiles on another screen", async () => {
  await openTrip();
  dispose();
  document.body.replaceChildren();
  profile().id = "B";
  vi.mocked(loadLog).mockClear();
  await show();
  expect(loadLog).not.toHaveBeenCalled();
  expect(document.querySelector(".journey-list")?.textContent).toContain("B1");
});

it("shows each trip's currency and does not rank costs in different currencies", async () => {
  prefs().fuelPrices = { gasoline: 6, us_regular: 1 };
  for (const index of [0, 1]) {
    document.querySelectorAll<HTMLInputElement>(".journey-list input")[index].click();
    await settle();
  }
  Array.from(document.querySelectorAll("button")).find((b) => b.textContent === t("journey.compare.button"))!.click();
  await settle();
  const row = Array.from(document.querySelectorAll("tr")).find((r) => r.querySelector("th")?.textContent === t("journey.compare.rows.costPerKm"))!;
  const [a, b, verdict] = row.querySelectorAll("td");
  expect(a.textContent).toContain("R$");
  expect(b.textContent).toMatch(/^\$ /);
  expect(verdict.textContent).toBe("—");
});

it("keeps the trim handles at the actual limits of the selection", async () => {
  await openTrip();
  const [start, end] = document.querySelectorAll<HTMLInputElement>(".journey-trim input");
  start.value = "59";
  start.dispatchEvent(new Event("input"));
  expect(start.value).toBe("50");
  end.value = "2";
  end.dispatchEvent(new Event("input"));
  expect(end.value).toBe("60");
});

it("warns when a note could not be saved", async () => {
  await openTrip();
  vi.mocked(saveJourney).mockResolvedValue(false);
  const note = document.querySelector("textarea")!;
  note.value = "test";
  note.dispatchEvent(new Event("change"));
  await settle();
  expect(document.querySelector(".toast-error")?.textContent).toBe(t("journey.editFailed"));
  expect(note.value).toBe("");
  const title = document.querySelector<HTMLInputElement>(".journey-main input[type=text]")!;
  title.value = "updated";
  title.dispatchEvent(new Event("change"));
  await settle();
  expect(vi.mocked(saveJourney).mock.calls.at(-1)?.[0]).toMatchObject({ note: "", name: "updated" });
});

it("keeps the last confirmed selection after a failed trim", async () => {
  await openTrip();
  vi.mocked(saveJourney).mockResolvedValue(false);
  const input = document.querySelector<HTMLInputElement>(".journey-trim input")!;
  input.value = "20";
  input.dispatchEvent(new Event("input"));
  Array.from(document.querySelectorAll("button")).find((b) => b.textContent === t("journey.trim.keep"))!.click();
  await settle();
  expect(saveJourney).toHaveBeenCalledOnce();
  expect(document.querySelector(".journey-main")?.textContent).not.toContain(t("journey.trim.active", { n: 1 }));
});
