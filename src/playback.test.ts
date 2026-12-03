import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AutoEvent, DtcInfo, Session } from "./api";
import { faultFreezeFrame, faultSamples } from "./playback-faults";
import { jumpToFault, seek, setSpeed, startPlayback, stopPlayback, togglePlay, type Playback } from "./playback";
import { state } from "./store";

vi.mock("./api", () => ({ api: { interpretFrames: async () => [] } }));

const troubleCode = (code: string): DtcInfo => ({
  code, description: "", system: "", generic: true, known: true, brand: null, translated: false,
});

const faults: AutoEvent[] = [
  { t_ms: 100, kind: "dtc_stored", code: "P0301" },
  { t_ms: 100, kind: "dtc_pending", code: "P0302" },
  { t_ms: 205, kind: "mil", code: "P0301" },
];

const recording: Session = {
  format_version: 1,
  app_version: "test",
  started_at_unix_ms: 0,
  protocol: "ISO 15765-4",
  pids: [],
  vehicle: { vin: null, calibration_id: null, ecu_name: null },
  adapter: "Simulator",
  frames: [
    { t_ms: 0, values: { rpm: 800, speed: 0 } },
    { t_ms: 90, values: { rpm: 900 } },
    { t_ms: 100, values: { speed: 5 } },
    { t_ms: 110, values: { rpm: 1200, new_sensor: 3 } },
    { t_ms: 200, values: { rpm: 1800 } },
  ],
  frameKeys: ["rpm", "speed", "new_sensor"],
  marks: [100, 100, 150, 205],
  events: [
    { t_ms: 50, kind: "performance_precise", code: "0-100", performance: { state: "armed" } },
    ...faults,
    { t_ms: 150, kind: "manual" },
  ],
  diagnostics: [
    { t_ms: 100, freeze: { dtc: troubleCode("P0301"), values: [{ key: "rpm", value: 1100 }] } },
    { t_ms: 205, freeze: { dtc: troubleCode("P0304"), values: [{ key: "rpm", value: 1799 }] } },
  ],
};

beforeEach(() => {
  vi.useFakeTimers();
  vi.stubGlobal("window", { setInterval });
  vi.stubGlobal("requestAnimationFrame", (f: () => void) => setTimeout(f, 1));
  vi.stubGlobal("cancelAnimationFrame", clearTimeout);
});

afterEach(() => {
  stopPlayback();
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

function player(): Playback {
  return state.playback!;
}

describe("fault playback", () => {
  it("stops on the exact instant even at fast speed and resumes past simultaneous events", () => {
    startPlayback("fault", recording);
    setSpeed(8);
    vi.advanceTimersByTime(50);
    expect(player()).toMatchObject({ playing: false, posMs: 100, faultIndex: 0, idx: 3 });
    jumpToFault(1);
    vi.advanceTimersByTime(1);
    expect(player()).toMatchObject({ playing: false, posMs: 100, faultIndex: 1, idx: 3 });
    togglePlay();
    vi.advanceTimersByTime(50);
    expect(player()).toMatchObject({ playing: false, posMs: 205, faultIndex: 2, idx: 5 });
  });

  it("supports skipping and seeking backward while leaving legacy marks unpaused", () => {
    startPlayback("fault", recording);
    seek(150);
    vi.advanceTimersByTime(1);
    expect(player()).toMatchObject({ playing: true, posMs: 150, faultIndex: null });
    jumpToFault(0);
    vi.advanceTimersByTime(1);
    expect(player()).toMatchObject({ playing: false, posMs: 100, faultIndex: 0, idx: 3 });
    startPlayback("old file", { ...recording, events: undefined });
    vi.advanceTimersByTime(100);
    expect(player()).toMatchObject({ playing: true, posMs: 100, faultIndex: null });
  });

  it("keeps a trailing manual mark on the timeline and reaches the exact end", () => {
    startPlayback("trailing mark", { ...recording, events: [], marks: [NaN, 725] });
    expect(player().durationMs).toBe(725);
    seek(725);
    vi.advanceTimersByTime(1);
    expect(player()).toMatchObject({ posMs: 725, idx: recording.frames.length, faultIndex: null });
    vi.advanceTimersByTime(50);
    expect(player().playing).toBe(false);
    togglePlay();
    vi.advanceTimersByTime(1);
    expect(player()).toMatchObject({ posMs: 0, idx: 1, playing: true });
  });

  it("uses each sensor's last finite sample and shows only a matching ECU snapshot", () => {
    const [confirmed, pending, wrongCode] = faults;
    expect(faultSamples(recording, confirmed)).toEqual([
      { key: "speed", value: 5, ageMs: 0 },
      { key: "rpm", value: 900, ageMs: 10 },
    ]);
    expect(faultSamples(recording, { ...confirmed, t_ms: 0 })).toHaveLength(2);
    expect(faultFreezeFrame(recording, confirmed)?.values[0].value).toBe(1100);
    expect(faultFreezeFrame(recording, pending)).toBeUndefined();
    expect(faultFreezeFrame(recording, wrongCode)).toBeUndefined();
    expect(faultFreezeFrame(recording, { ...confirmed, t_ms: 105 })).toBeUndefined();
  });
});
