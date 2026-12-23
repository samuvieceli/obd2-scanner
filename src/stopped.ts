// Questions that open over the screen are only for a car that is stopped.
import { api } from "./api";
import { hasLiveReadings, isSupported, recentValue, state } from "./store";

/** Whether the car is moving now. A car that does not report its speed counts as stopped. */
export async function isMoving(): Promise<boolean> {
  let speed = hasLiveReadings() ? recentValue("speed") : undefined;
  if (speed === undefined && isSupported("speed") && !state.playback) {
    speed = (await api.readPids(["speed"]).catch((): Record<string, number> => ({}))).speed;
  }
  return !!speed;
}
