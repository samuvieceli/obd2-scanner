import { expect, it, vi } from "vitest";

// The first-start notice must open at the top (title focused, no scroll to
// the "Li e concordo" button), with the buttons kept visible.
type Fake = { tag: string; props: Record<string, unknown> | null; focus: ReturnType<typeof vi.fn>; scrollTop: number; showModal(): void; querySelector(s: string): Fake | null; kids: Fake[] };
const made: Fake[] = [];
const mk = (tag: string, props: Record<string, unknown> | null = null, ...rest: unknown[]): Fake => {
  const kids = rest.flat(2).filter((k): k is Fake => typeof k === "object" && k !== null);
  const f: Fake = { tag, props, focus: vi.fn(), scrollTop: 5, showModal() {}, kids, querySelector(sel) {
    const walk = (n: Fake): Fake | null => (`#${n.props?.id}` === sel ? n : n.kids.map(walk).find(Boolean) ?? null);
    return walk(f);
  } };
  made.push(f);
  return f;
};
vi.mock("./ui", () => ({ h: mk, button: (_l: string, _c: unknown) => mk("button"), toast: vi.fn(), clear: vi.fn() }));
vi.mock("./i18n", () => ({ getLang: () => "pt-BR", LANGS: [], onLangChange: vi.fn(), t: (k: string) => k }));
vi.mock("./units", () => ({ changeLanguage: vi.fn() }));
vi.mock("./safety", () => ({ acceptSafety: vi.fn(), SAFETY_ITEMS: [], safetyPending: () => true }));
vi.mock("./views/blackbox-intro", () => ({ askBlackboxIfNeeded: vi.fn() }));
vi.mock("@tauri-apps/api/window", () => ({ getCurrentWindow: vi.fn() }));

it("opens at the top: title focused without scrolling, button not focused", async () => {
  vi.stubGlobal("document", { body: { append: vi.fn() } });
  const { openSafetyNotice } = await import("./views/safety");
  openSafetyNotice();
  const title = made.find((f) => f.props?.id === "safety-title")!;
  const dialog = made.find((f) => f.tag === "dialog")!;
  const buttons = made.filter((f) => f.tag === "button");
  expect(title.focus).toHaveBeenCalledWith({ preventScroll: true });
  expect(buttons.every((b) => b.focus.mock.calls.length === 0)).toBe(true);
  expect(dialog.scrollTop).toBe(0);
  expect(made.some((f) => String(f.props?.class).includes("safety-actions"))).toBe(true);
});
