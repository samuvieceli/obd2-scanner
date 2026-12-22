// Freeze frame: what the car recorded when a trouble code was set. Read along
// with the codes and told as one sentence ("a 80 km/h, com o motor quente").
import { api, type DtcReport, type FreezeFrame } from "./api";
import { getLang, t } from "./i18n";
import { ENGINE_RUNNING_RPM } from "./limits";
import { diagnosticRequest } from "./reading-context";
import { emit, state } from "./store";

/** From here on the engine is called hot; below `cold`, cold (°C). */
const TEMP = { hot: 80, cold: 50 };

/** The moment of the fault in one sentence; `null` when the frame has none of its values. */
export function freezeSentence(f: FreezeFrame): string | null {
  const value = (key: string) => {
    const v = f.values.find((x) => x.key === key)?.value;
    return v !== undefined && Number.isFinite(v) ? v : undefined;
  };
  const speed = value("speed");
  const rpm = value("rpm");
  const temp = value("coolant_temp") ?? value("coolant_temp_1");
  const load = value("engine_load");
  const parts: string[] = [];
  if (speed !== undefined) parts.push(speed > 0 ? t("dtc.freezeAt.moving", { v: Math.round(speed) }) : t("dtc.freezeAt.stopped"));
  if (rpm !== undefined) parts.push(rpm >= ENGINE_RUNNING_RPM ? t("dtc.freezeAt.rpm", { v: Math.round(rpm) }) : t("dtc.freezeAt.engineOff"));
  if (temp !== undefined) parts.push(t(`dtc.freezeAt.${temp >= TEMP.hot ? "hot" : temp < TEMP.cold ? "cold" : "warming"}`, { v: Math.round(temp) }));
  if (load !== undefined && rpm !== 0) parts.push(t("dtc.freezeAt.load", { v: Math.round(load) }));
  return parts.length ? t("dtc.freezeAt.sentence", { parts: parts.join(", ") }) : null;
}

/**
 * Reads the freeze frame right after the codes, when there is a confirmed one
 * (only those keep a frame). A car without this answer changes nothing.
 */
export async function readFreezeWithCodes(codes: DtcReport | null): Promise<void> {
  // The frame on screen belongs to a code the car no longer keeps.
  const shown = state.freeze?.dtc?.code;
  if (codes && codes.storedAvailable !== false && shown && !codes.stored.some((d) => d.code === shown)) {
    state.freeze = null;
    emit("dtcs");
  }
  if (!codes?.stored.length) return;
  const latest = diagnosticRequest("freeze");
  if (!latest()) return;
  const frame = await api.readFreezeFrame(getLang()).catch(() => null);
  if (!frame || !latest()) return;
  state.freeze = frame;
  emit("dtcs");
}
