import type { LiveFrame } from "./api";

type TimedFrame = Pick<LiveFrame, "values" | "t_ms" | "speed_age_ms" | "sample_ages_ms">;

/** Rust's Values stores ages in ASCII key order, regardless of JSON insertion order. */
export function sampleAges(frame: TimedFrame): Record<string, number> {
  const ages: Record<string, number> = {};
  if (frame.speed_age_ms != null && Number.isFinite(frame.speed_age_ms) && frame.speed_age_ms >= 0) ages.speed = frame.speed_age_ms;
  const samples = frame.sample_ages_ms;
  if (samples?.length) {
    const keys = Object.keys(frame.values).sort();
    if (keys.length === samples.length) {
      keys.forEach((key, i) => {
        if (Number.isFinite(samples[i]) && samples[i] >= 0) ages[key] = samples[i];
      });
    }
  }
  return ages;
}

/** With no ordering evidence use the RPM in this frame. If the reply
 * predates a transition, the preceding known engine state is the reference. */
export function sampleRpm(frame: TimedFrame, ages: Record<string, number>, key: string, previous?: number) {
  return ages[key] > ages.rpm && previous !== undefined ? previous : frame.values.rpm ?? previous;
}
