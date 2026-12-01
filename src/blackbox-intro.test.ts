import { afterEach, describe, expect, it, vi } from "vitest";

function storage(initial: Record<string, string> = {}) {
  const data = new Map(Object.entries(initial));
  vi.stubGlobal("localStorage", {
    getItem: (key: string) => data.get(key) ?? null,
    setItem: (key: string, value: string) => void data.set(key, value),
  });
}

afterEach(() => vi.unstubAllGlobals());

describe("black box first-start question", () => {
  it("is pending until answered, then never again", async () => {
    storage();
    const { blackboxQuestionPending, markBlackboxAnswered } = await import("./blackbox-intro");
    expect(blackboxQuestionPending()).toBe(true);
    markBlackboxAnswered();
    expect(blackboxQuestionPending()).toBe(false);
  });

  it("is not asked of someone who already had the black box on", async () => {
    storage({ prefs: JSON.stringify({ blackbox: true }) });
    const { blackboxQuestionPending } = await import("./blackbox-intro");
    expect(blackboxQuestionPending()).toBe(false);
  });

  it("is asked when the stored preferences only hold the default (off)", async () => {
    storage({ prefs: JSON.stringify({ blackbox: false }) });
    const { blackboxQuestionPending } = await import("./blackbox-intro");
    expect(blackboxQuestionPending()).toBe(true);
  });

  it("is asked every time when the storage is not available", async () => {
    vi.stubGlobal("localStorage", {
      getItem: () => { throw new Error("blocked"); },
      setItem: () => { throw new Error("blocked"); },
    });
    const { blackboxQuestionPending, markBlackboxAnswered } = await import("./blackbox-intro");
    markBlackboxAnswered();
    expect(blackboxQuestionPending()).toBe(true);
  });
});
