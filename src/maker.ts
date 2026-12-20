// Manufacturer parameters: extra readings some car models give beyond the
// standard ones (oil temperature, engaged gear...), read with service 21/22
// from one control unit. The data comes from the open project OBDb and is
// built into the program (crates/obd-core/src/maker.rs). The user picks the
// car model in the profile; the VIN suggests the make. Parameters nobody
// confirmed on a real car are "experimental" and hidden unless asked for.
import { api, isTauri, type MakerModel, type MakerParam } from "./api";
import { getLang, onLangChange, setExtraPidTexts, t } from "./i18n";
import { british } from "./locales/en-GB";
import { profile, saveProfile } from "./prefs";
import { adapterIsCan, emit, isMakerKey, isSupported, notSaving, on, readKeys, setLiveKeys, state, vehicleParametersReady } from "./store";

let models: MakerModel[] = [];
/** model|year|language of the parameters in state.maker. */
let loadedFor = "";
let pending: { key: string; task: Promise<void> } | undefined;
let loadVersion = 0;

export function makerModels(): MakerModel[] {
  return models;
}

/** Model year from the VIN, when the car told it. */
export function makerYear(): number | null {
  return state.vehicle?.vinInfo?.model_year ?? null;
}

/** Models of the make the VIN points to ("Toyota (Brasil)" → Toyota models). */
export function suggestedModels(): MakerModel[] {
  const maker = (state.vehicle?.vinInfo?.manufacturer ?? "").toLowerCase();
  if (!maker) return [];
  return models.filter((m) => maker.includes(m.make.toLowerCase()));
}

export function makerExperimental(): boolean {
  return profile().makerExperimental ?? false;
}

/** Whether a parameter is offered: confirmed, or experimental ones shown. */
export function makerOffered(p: MakerParam): boolean {
  return p.verified || makerExperimental();
}

export function unconfirmedMakerGroups(params: readonly MakerParam[]): string[][] {
  const groups = new Map<number, string[]>();
  for (const param of params) {
    if (!makerOffered(param) || isSupported(param.key)) continue;
    const id = param.request_group;
    const keys = groups.get(id);
    if (keys) keys.push(param.key);
    else groups.set(id, [param.key]);
  }
  return [...groups.values()];
}

/** One catalogued request per invocation leaves room for live polling. */
export async function checkMakerSupport(
  signal: AbortSignal,
  progress: (done: number, total: number) => void,
): Promise<void> {
  const { maker, connectionId, linkRevision, adapter } = state;
  const current = () =>
    !signal.aborted && state.connectionId === connectionId && state.linkRevision === linkRevision && state.maker === maker
    && state.adapter === adapter && vehicleParametersReady() && adapterIsCan();
  const groups = unconfirmedMakerGroups([...maker.values()]);
  progress(0, groups.length);
  let changed = false;
  try {
    for (const [i, keys] of groups.entries()) {
      if (!current()) break;
      const confirmed = await api.checkMakerParameters(connectionId, keys, linkRevision);
      if (!current()) break;
      for (const key of confirmed) {
        if (!state.answeredLiveKeys.has(key)) changed = true;
        state.answeredLiveKeys.add(key);
      }
      progress(i + 1, groups.length);
      // Let the worker resume its next cycle before queuing another check.
      await new Promise((resolve) => setTimeout(resolve, 100));
    }
  } finally {
    if (changed && state.connectionId === connectionId) emit("live-keys");
  }
}

/** Loads the parameters of the profile's model (again when the model, the
 *  model year or the language changed). */
export function loadMaker(): Promise<void> {
  if (!isTauri()) return Promise.resolve();
  const id = profile().makerModel ?? null;
  const year = makerYear();
  const lang = getLang();
  const wanted = `${id}|${year}|${lang}`;
  if (pending?.key === wanted) return pending.task;
  if (!pending && wanted === loadedFor) return Promise.resolve();
  const version = ++loadVersion;
  const scope = `${id}|${year}|`;
  const hadParams = state.maker.size > 0;
  if (!loadedFor.startsWith(scope)) {
    loadedFor = "";
    state.maker = new Map();
    emit("maker");
    if (hadParams && state.polling && state.connection === "connected") {
      void api.setLive(readKeys(), true, undefined, state.connectionId).catch(() => undefined);
    }
  }
  const task = Promise.resolve().then(async () => {
    try {
      if (!models.length) models = await api.makerModels();
      const params = id ? await api.makerParams(id, year, lang) : [];
      if (version !== loadVersion) return;
      loadedFor = wanted;
      state.maker = new Map(params.map((p) => [p.key, p]));
      if (params.length && state.polling && state.connection === "connected") {
        await api.setLive(readKeys(), true, undefined, state.connectionId).catch(() => undefined);
      }
    } catch (e) {
      console.error(e);
    } finally {
      if (version === loadVersion) {
        pending = undefined;
        emit("maker");
      }
    }
  });
  pending = { key: wanted, task };
  return task;
}

export async function chooseMakerModel(id: string | null) {
  if (notSaving() || state.deletingProfile) return;
  const owner = profile().id;
  saveProfile({ makerModel: id });
  await loadMaker();
  if (notSaving() || state.deletingProfile || profile().id !== owner || (profile().makerModel ?? null) !== id) return;
  // Parameters of the previous model are not read any more.
  const keys = state.liveKeys.filter((k) => !isMakerKey(k) || state.maker.has(k));
  if (keys.length === state.liveKeys.length) return;
  setLiveKeys(keys);
  if (state.connection === "connected") await api.setLive(readKeys(), state.polling, undefined, state.connectionId).catch(() => undefined);
}

export function setMakerExperimental(on_: boolean) {
  if (notSaving() || state.deletingProfile) return;
  saveProfile({ makerExperimental: on_ });
  emit("maker");
}

/** Text of a value with named states (on/off, a gear...), or null. */
export function stateLabel(key: string, v: number): string | null {
  const s = state.maker.get(key)?.states?.find((x) => x.raw === Math.round(v));
  if (!s) return state.maker.get(key)?.states ? String(v) : null;
  if (s.word) return t(`maker.word.${s.word}`);
  const lang = getLang();
  const text = lang === "pt-BR" ? s.pt : s.en;
  return text === undefined ? String(v) : lang === "en-GB" ? british(text) : text;
}

setExtraPidTexts((key) => {
  const p = state.maker.get(key);
  if (!p) return undefined;
  const note = t(p.verified ? "maker.tipVerified" : "maker.tipExperimental");
  const group = t(`maker.group.${p.group}`);
  const desc = p.description ?? t(p.states ? "maker.stateDescription" : "maker.readingDescription", {
    group: group.startsWith("maker.") ? p.group : group,
  });
  return { name: p.name, short: p.name, desc, note, typical: "" };
});

on("profile", () => void loadMaker());
on("connection", () => void loadMaker());
onLangChange(() => void loadMaker());
