// Plausibility check for vehicle speed samples.
//
// Cheap adapters and some cars now and then answer a garbage speed (255 km/h
// for one sample, or 0 in the middle of a highway run). No road car speeds up
// or brakes harder than about 1.5 g, so a jump that would need more than that
// is a reading error, not the car. Pure logic, no DOM.

/** Fastest real change of speed, in m/s² (about 1.5 g; hard braking is ~1 g). */
export const MAX_ACCEL_MS2 = 15;
/** Jumps up to this many km/h always pass (rounding, slow samples). */
const ALWAYS_OK_KMH = 10;

/** True when going from `prev` to `v` km/h in `dtS` seconds is physically impossible. */
export function implausibleJump(prev: number, v: number, dtS: number): boolean {
  const dv = Math.abs(v - prev);
  return dv > ALWAYS_OK_KMH && dtS > 0 && dv / 3.6 / dtS > MAX_ACCEL_MS2;
}

/**
 * Live filter: drops a single impossible sample. When the next one is also
 * impossible compared with the last good speed, the jump was real (or the
 * last good value was the wrong one) and the stream follows the new value.
 *
 * Frames that carry only other sensors (say, RPM) hand back the speed kept in
 * the cache. `readAt` is when that speed was really read: the same `readAt`
 * means the same sample, so it gets the same verdict and is never judged (or
 * counted) a second time. Without `readAt` every call is a new sample.
 */
export class SpeedFilter {
  private last: { t: number; v: number } | null = null;
  private rejected = false;
  private seen: { readAt: number; v: number; result: number | undefined } | null = null;

  /** `t` in seconds. Returns the speed to use, or undefined to skip this sample. */
  push(t: number, v: number | undefined, readAt?: number): number | undefined {
    if (v === undefined || !Number.isFinite(v) || v < 0) return undefined;
    if (readAt !== undefined && this.seen && this.seen.readAt === readAt && this.seen.v === v) return this.seen.result;
    const result = this.judge(t, v);
    this.seen = readAt === undefined ? null : { readAt, v, result };
    return result;
  }

  private judge(t: number, v: number): number | undefined {
    const last = this.last;
    if (last && t > last.t && !this.rejected && implausibleJump(last.v, v, t - last.t)) {
      this.rejected = true;
      return undefined;
    }
    this.rejected = false;
    this.last = { t, v };
    return v;
  }

  reset() {
    this.last = null;
    this.rejected = false;
    this.seen = null;
  }
}

/**
 * For a whole log: indexes of samples that jump away and straight back (one
 * isolated glitch). `t` in seconds; missing speeds are undefined.
 */
export function speedSpikes(t: number[], v: (number | undefined)[]): Set<number> {
  const out = new Set<number>();
  let prev = -1;
  for (let i = 0; i < v.length; i++) {
    const x = v[i];
    if (x === undefined) continue;
    if (prev >= 0) {
      const p = v[prev]!;
      let next = i + 1;
      while (next < v.length && v[next] === undefined) next++;
      const away = implausibleJump(p, x, t[i] - t[prev]);
      const back = next >= v.length || implausibleJump(x, v[next]!, t[next] - t[i]);
      if (away && back) {
        out.add(i);
        continue; // the glitch is not the reference for the next sample
      }
    }
    prev = i;
  }
  return out;
}
