import { describe, expect, it } from "vitest";
import { isFiniteNumber, isRecord, isStringArray, readJson, readList, readText, removeKey, storedKeys, writeJson, writeText } from "./storage";

function memory(initial: Record<string, string> = {}) {
  const data = new Map(Object.entries(initial));
  return {
    getItem: (k: string) => data.get(k) ?? null,
    setItem: (k: string, v: string) => void data.set(k, v),
    data,
  };
}

describe("saved settings and lists", () => {
  it("reads back what was written", () => {
    const s = memory();
    expect(writeJson("keys", ["rpm", "speed"], s)).toBe(true);
    expect(readJson("keys", isStringArray, [], s)).toEqual(["rpm", "speed"]);
  });

  it("falls back on missing, damaged or wrongly shaped values", () => {
    const s = memory({ broken: "{oops", wrong: "42", mixed: '["rpm", 3]' });
    expect(readJson("missing", isStringArray, ["x"], s)).toEqual(["x"]);
    expect(readJson("broken", isStringArray, ["x"], s)).toEqual(["x"]);
    expect(readJson("wrong", isStringArray, null as string[] | null, s)).toBeNull();
    expect(readJson("mixed", isStringArray, [], s)).toEqual([]);
  });

  it("drops only the damaged entries of a list", () => {
    const s = memory({ list: '[{"id":"a","n":1}, null, "x", {"id":"b","n":"2"}, {"id":"c","n":3}]' });
    const ok = (v: unknown): v is { id: string; n: number } => isRecord(v) && typeof v.id === "string" && isFiniteNumber(v.n);
    expect(readList("list", ok, s).map((e) => e.id)).toEqual(["a", "c"]);
    expect(readList("missing", ok, s)).toEqual([]);
    expect(readList("list", ok, memory({ list: '{"id":"a"}' }))).toEqual([]);
  });

  it("reports a full or blocked storage instead of throwing", () => {
    const full = {
      setItem: () => {
        throw new Error("QuotaExceededError");
      },
    };
    expect(writeJson("k", [1], full)).toBe(false);
    expect(readJson("k", isStringArray, [], { getItem: () => { throw new Error("blocked"); } })).toEqual([]);
  });

  it("keeps plain texts and forgets keys, quietly when the storage is blocked", () => {
    const s = memory({ theme: "dark" });
    expect(readText("theme", s)).toBe("dark");
    expect(readText("missing", s)).toBeNull();
    expect(writeText("lang", "pt-BR", s)).toBe(true);
    expect(readText("lang", s)).toBe("pt-BR");
    const blocked = () => {
      throw new Error("SecurityError");
    };
    expect(readText("theme", { getItem: blocked })).toBeNull();
    expect(writeText("theme", "dark", { setItem: blocked })).toBe(false);
    expect(removeKey("theme", { removeItem: blocked })).toBe(false);
    expect(readText("theme", undefined)).toBeNull();
    expect(writeText("theme", "dark", undefined)).toBe(false);
    expect(storedKeys(undefined)).toEqual([]);
  });

  it("forgets a key", () => {
    const data = new Map([["fill:a", "{}"]]);
    expect(removeKey("fill:a", { removeItem: (k: string) => void data.delete(k) })).toBe(true);
    expect(data.has("fill:a")).toBe(false);
  });

  it("checks numbers usable in calculations", () => {
    expect([1, 0, -2.5].every(isFiniteNumber)).toBe(true);
    expect([NaN, Infinity, "1", null].some(isFiniteNumber)).toBe(false);
  });
});
