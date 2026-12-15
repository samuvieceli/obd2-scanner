// Reading and writing the small things the program remembers between runs
// (settings, lists of results) in the window's localStorage. Everything it
// reads is checked: a value from an older version, a damaged entry or a
// full disk falls back to the default instead of breaking a screen, and
// list entries of the wrong shape are dropped one by one, not the whole
// list. Big data (trips of the Viagem screen) lives in IndexedDB instead,
// see journey-store.ts.

type Reader = Pick<Storage, "getItem">;
type Writer = Pick<Storage, "setItem">;

/** The default store, or none (tests in Node, storage blocked). */
function local(): Storage | undefined {
  try {
    return globalThis.localStorage;
  } catch {
    return undefined;
  }
}

/**
 * The JSON value saved under `key` if `valid` accepts it, else `fallback`
 * (nothing saved, damaged text or a value of the wrong shape).
 */
export function readJson<T>(key: string, valid: (v: unknown) => v is T, fallback: T, store: Reader | undefined = local()): T {
  try {
    const text = store?.getItem(key);
    if (text == null) return fallback;
    const v: unknown = JSON.parse(text);
    return valid(v) ? v : fallback;
  } catch {
    return fallback;
  }
}

/** A saved list, keeping only the entries `valid` accepts. */
export function readList<T>(key: string, valid: (v: unknown) => v is T, store: Reader | undefined = local()): T[] {
  const list = readJson(key, Array.isArray, [] as unknown[], store);
  return list.filter(valid);
}

/**
 * A saved list exactly as stored, for changing it: [] when nothing is saved,
 * undefined when it cannot be trusted (storage blocked, damaged text, not a
 * list). Unlike `readList`, a failure is never turned into an empty list, so a
 * change cannot overwrite entries it failed to read.
 */
export function readRawList(key: string, store: Reader | undefined = local()): unknown[] | undefined {
  try {
    if (!store) return undefined;
    const text = store.getItem(key);
    if (text == null) return [];
    const v: unknown = JSON.parse(text);
    return Array.isArray(v) ? v : undefined;
  } catch {
    return undefined;
  }
}

/**
 * Changes a saved list from a fresh, strict read. `change` gets the entries as
 * stored (other entries keep every field) and returns the new list, or the
 * same array to leave it unwritten. False, with nothing written, when the list
 * could not be read or saved.
 */
export function updateList(key: string, change: (list: unknown[]) => unknown[], store: (Reader & Writer) | undefined = local()): boolean {
  const list = readRawList(key, store);
  if (!list) return false;
  const next = change(list);
  return next === list || writeJson(key, next, store);
}

/** Saves `value` as JSON. False when it could not be saved (storage full or blocked): it then lives for this session only. */
export function writeJson(key: string, value: unknown, store: Writer | undefined = local()): boolean {
  try {
    if (!store) return false;
    store.setItem(key, JSON.stringify(value));
    return true;
  } catch {
    return false;
  }
}

/** The text saved under `key`, or null (nothing saved, storage blocked). */
export function readText(key: string, store: Reader | undefined = local()): string | null {
  try {
    return store?.getItem(key) ?? null;
  } catch {
    return null;
  }
}

/** Saves a plain text. False when it could not be saved (storage full or blocked). */
export function writeText(key: string, value: string, store: Writer | undefined = local()): boolean {
  try {
    if (!store) return false;
    store.setItem(key, value);
    return true;
  } catch {
    return false;
  }
}

/** Forgets `key`. False when the storage is blocked. */
export function removeKey(key: string, store: Pick<Storage, "removeItem"> | undefined = local()): boolean {
  try {
    if (!store) return false;
    store.removeItem(key);
    return true;
  } catch {
    return false;
  }
}

/** Names of everything saved, sorted (for the debug diary). */
export function storedKeys(store: Storage | undefined = local()): string[] {
  try {
    return store ? Object.keys(store).sort() : [];
  } catch {
    return [];
  }
}

export function isStringArray(v: unknown): v is string[] {
  return Array.isArray(v) && v.every((x) => typeof x === "string");
}

/** A plain object (not null, not a list). */
export function isRecord(v: unknown): v is Record<string, unknown> {
  return typeof v === "object" && v !== null && !Array.isArray(v);
}

/** A number that can be used in a calculation (not NaN, not infinite). */
export function isFiniteNumber(v: unknown): v is number {
  return typeof v === "number" && Number.isFinite(v);
}
