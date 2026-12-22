// Questions that open over the screen wait for the car to be stopped.
import { api } from "./api";
import { hasLiveReadings, isSupported, on, recentValue, state } from "./store";

const dialogOpen = () => !!document.querySelector('dialog[open], [aria-modal="true"]');

/**
 * Runs `ask` now if the car is stopped, or as soon as the readings show it
 * stopped. Only a known speed holds the question: a car that does not report
 * it is asked right away. `valid` ends the wait (another car, link lost).
 */
export async function whenStopped(valid: () => boolean, ask: () => void): Promise<void> {
  let speed = hasLiveReadings() ? recentValue("speed") : undefined;
  if (speed === undefined && isSupported("speed") && !state.playback) {
    speed = (await api.readPids(["speed"]).catch((): Record<string, number> => ({}))).speed;
  }
  if (!valid()) return;
  if (!speed) return ask();
  const off = on("frame", () => {
    if (!valid()) return off();
    if (recentValue("speed") !== 0 || dialogOpen()) return;
    off();
    ask();
  });
}
