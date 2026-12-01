import { afterEach, describe, expect, it, vi } from "vitest";

/** Minimal stand-ins for the page: the app root and the element that has the focus. */
function fakePage() {
  class FakeElement {
    inert = false;
    isConnected = true;
    focused = 0;
    focus() {
      this.focused++;
    }
  }
  const app = new FakeElement();
  const opener = new FakeElement();
  vi.stubGlobal("HTMLElement", FakeElement);
  vi.stubGlobal("document", { getElementById: (id: string) => (id === "app" ? app : null), activeElement: opener });
  return { app, opener };
}

afterEach(() => {
  vi.unstubAllGlobals();
  vi.resetModules();
});

describe("lockBackground", () => {
  it("makes the screen behind unreachable and gives the focus back when released", async () => {
    const { app, opener } = fakePage();
    const { lockBackground } = await import("./ui");
    const release = lockBackground();
    expect(app.inert).toBe(true);
    release();
    expect(app.inert).toBe(false);
    expect(opener.focused).toBe(1);
  });

  it("keeps the background locked until the last of two windows closes, and releasing twice is harmless", async () => {
    const { app } = fakePage();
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
    const { opener } = fakePage();
    const { lockBackground } = await import("./ui");
    const release = lockBackground();
    opener.isConnected = false;
    release();
    expect(opener.focused).toBe(0);
  });
});
