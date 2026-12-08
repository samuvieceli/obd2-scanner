// @vitest-environment happy-dom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

/** A real page (happy-dom): the app root with a button that has the focus. */
function page() {
  document.body.innerHTML = '<div id="app"><button id="opener">Abrir</button></div>';
  const app = document.getElementById("app")!;
  const opener = document.getElementById("opener") as HTMLButtonElement;
  opener.focus();
  return { app, opener };
}

beforeEach(() => vi.resetModules());
afterEach(() => {
  document.body.innerHTML = "";
});

describe("lockBackground", () => {
  it("makes the screen behind unreachable and gives the focus back when released", async () => {
    const { app, opener } = page();
    const { lockBackground } = await import("./ui");
    const release = lockBackground();
    expect(app.inert).toBe(true);
    (document.activeElement as HTMLElement | null)?.blur();
    release();
    expect(app.inert).toBe(false);
    expect(document.activeElement).toBe(opener);
  });

  it("keeps the background locked until the last of two windows closes, and releasing twice is harmless", async () => {
    const { app } = page();
    const { lockBackground } = await import("./ui");
    const first = lockBackground();
    const second = lockBackground();
    first();
    first();
    expect(app.inert).toBe(true);
    second();
    expect(app.inert).toBe(false);
  });

  it("does not move the focus to an element that left the page", async () => {
    const { opener } = page();
    const { lockBackground } = await import("./ui");
    const release = lockBackground();
    opener.remove();
    release();
    expect(document.activeElement).not.toBe(opener);
  });

  it("also makes an open window under body inert until released, but not other elements", async () => {
    page();
    const overlay = document.createElement("div");
    overlay.className = "overlay";
    const toast = document.createElement("div");
    toast.className = "toasts";
    document.body.append(overlay, toast);
    const { lockBackground } = await import("./ui");
    const release = lockBackground();
    expect(overlay.inert).toBe(true);
    expect(toast.inert).toBe(false);
    release();
    expect(overlay.inert).toBe(false);
  });
});
