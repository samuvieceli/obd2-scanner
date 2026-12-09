// @vitest-environment happy-dom
import { describe, expect, it, vi } from "vitest";

vi.mock("./api", () => ({
  api: new Proxy({}, { get: () => () => Promise.resolve(undefined) }),
  isTauri: () => false,
}));
vi.mock("@tauri-apps/plugin-opener", () => ({ openUrl: vi.fn(), revealItemInDir: vi.fn() }));
vi.mock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({}) }));

describe("pre-purchase result on a real page", () => {
  it("opens only problems and points of attention, and puts what to ask and do at the top", async () => {
    const { setLang } = await import("./i18n");
    setLang("pt-BR");
    const { evaluate } = await import("./prepurchase");
    const { itemList, nextSteps } = await import("./views/prepurchase");
    // Warm engine at the start (attention), low battery at rest (attention), the rest not read.
    const items = evaluate({ startCoolant: 85, restV: 12.2 });

    const list = itemList(items, {});
    const open = [...list.querySelectorAll(".pp-sections > section > ul > li")];
    expect(open.length).toBe(items.filter((i) => i.light === "warn" || i.light === "bad").length);
    expect(open.every((li) => li.classList.contains("pp-warn") || li.classList.contains("pp-bad"))).toBe(true);
    const folded = [...list.querySelectorAll("details.pp-rest li")];
    expect(folded.length).toBe(items.length - open.length);
    expect(list.querySelector("details.pp-rest")?.hasAttribute("open")).toBe(false);

    const top = nextSteps(items);
    expect(top.textContent).toContain("Pergunte ao vendedor");
    expect(top.textContent).toContain("Partida a frio");
    expect(top.textContent).toContain("Negociar:");

    const fine = nextSteps(evaluate({}));
    expect(fine.textContent).not.toContain("Pergunte ao vendedor");
  });
});
