import { describe, expect, it } from "vitest";
import { isFiniteNumber, isRecord, isStringArray, readJson, readList, readRawList, readText, removeKey, storedKeys, updateList, writeJson, writeText } from "./storage";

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

describe("changing a saved list", () => {
  const store = (text: string | null, failRead = false) => {
    const data = new Map<string, string>();
    if (text !== null) data.set("k", text);
    return {
      data,
      getItem: (k: string) => { if (failRead) throw new Error("blocked"); return data.get(k) ?? null; },
      setItem: (k: string, v: string) => void data.set(k, v),
    };
  };

  it("reads nothing saved as an empty list, and a damaged or blocked list as unknown", () => {
    expect(readRawList("k", store(null))).toEqual([]);
    expect(readRawList("k", store('[{"a":1},2]'))).toEqual([{ a: 1 }, 2]);
    expect(readRawList("k", store('[{"a":1'))).toBeUndefined();
    expect(readRawList("k", store('{"a":1}'))).toBeUndefined();
    expect(readRawList("k", store("[]", true))).toBeUndefined();
    expect(readRawList("k", undefined)).toBeUndefined();
  });

  it("never overwrites a list it could not read", () => {
    const damaged = store('[{"a":1}');
    expect(updateList("k", (l) => [...l, { b: 2 }], damaged)).toBe(false);
    expect(damaged.data.get("k")).toBe('[{"a":1}');
    const blocked = store('[{"a":1}]', true);
    expect(updateList("k", () => [], blocked)).toBe(false);
    expect(blocked.data.get("k")).toBe('[{"a":1}]');
  });

  it("keeps the other entries exactly as saved and skips writing an unchanged list", () => {
    const s = store('[{"a":1,"extra":"x"},"odd",{"a":2}]');
    expect(updateList("k", (l) => l.filter((v) => (v as { a?: number }).a !== 2), s)).toBe(true);
    expect(JSON.parse(s.data.get("k")!)).toEqual([{ a: 1, extra: "x" }, "odd"]);
    let writes = 0;
    const counted = { ...s, setItem: () => void writes++ };
    expect(updateList("k", (l) => l, counted)).toBe(true);
    expect(writes).toBe(0);
  });
});
