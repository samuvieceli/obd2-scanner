import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AutoEvent, DtcInfo, Session } from "./api";
import { faultFreezeFrame, faultSamples } from "./playback-faults";
import { isSeeking, jumpToFault, seek, setSpeed, startPlayback, stopPlayback, togglePlay, type Playback } from "./playback";
import { on, state } from "./store";
import { api } from "./api";
import { initAlerts, getActiveAlerts, getAlertHistory } from "./alerts";
import { Drive } from "./summary";
import { initDriveSummary } from "./views/drive-summary";
import { TrimMap } from "./trims";
import { initTrimCollector } from "./views/guided";
import { logFromFrames } from "./journey";
import { SessionDerivedTracker } from "./recording-statistics";
import { initTrip, trip } from "./trip";

vi.mock("./plot-size", () => ({ responsivePlot: vi.fn() }));
vi.mock("./api", () => ({ api: { interpretFrames: vi.fn(async () => []) } }));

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
  it("keeps frames before zero in the first checkpoint and restores them on rewind", () => {
    startPlayback("negative time", {
      ...recording, events: [], marks: [],
      frames: [{ t_ms: -100, values: { coolant_temp: 77 } }, ...recording.frames],
    });
    expect(player().checkpoints.map(({ idx, tMs }) => [idx, tMs])).toEqual([[0, -100], [1, 0]]);
    seek(200);
    vi.advanceTimersByTime(1);
    seek(0);
    vi.advanceTimersByTime(1);
    expect(state.latest.coolant_temp).toBe(77);
  });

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
    seek(NaN);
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

  it("builds 10s checkpoints and restores identical state.latest and posMs on backward seek", () => {
    const longSession: Session = {
      ...recording,
      marks: [],
      events: [],
      diagnostics: [],
      frames: [
        { t_ms: 0, values: { rpm: 800, speed: 0, coolant_temp: 70 } },
        { t_ms: 4_000, values: { rpm: 1400, speed: 20 } },
        { t_ms: 9_000, values: { rpm: 2000 }, missing: ["coolant_temp"] },
        { t_ms: 12_000, values: { rpm: 2400, speed: 45 } },
        { t_ms: 17_500, values: { rpm: 2800, throttle: 35 } },
        { t_ms: 23_000, values: { rpm: 3100, speed: 60 } },
        { t_ms: 35_000, values: { rpm: 1100 } }, // 12s gap (> 10s) clears earlier speed/throttle
        { t_ms: 37_000, values: { rpm: 1500, speed: 30 } },
      ],
    };

    // Linear playback reference at each target timestamp
    const targets = [17_500, 12_000, 23_000, 35_000, 9_000, 4_000, 0];
    const expected = new Map<number, { posMs: number; latest: Record<string, number>; idx: number }>();
    for (const target of targets) {
      startPlayback("linear", longSession);
      seek(target);
      vi.advanceTimersByTime(10);
      expected.set(target, {
        posMs: player().posMs,
        latest: { ...state.latest },
        idx: player().idx,
      });
    }

    // Start playback and advance to end, then backward-seek across checkpoints
    startPlayback("checkpointed", longSession);
    expect(player().checkpoints.map((c) => c.tMs)).toEqual([0, 10_000, 20_000, 30_000]);
    expect(player().checkpoints[1].restore).toBeUndefined();

    seek(37_000);
    vi.advanceTimersByTime(10);
    expect(player().posMs).toBe(37_000);
    expect(player().checkpoints[1].missing).toContain("coolant_temp");
    expect(player().checkpoints[1].restore).toBeDefined();

    let seekingDuringFrame = false;
    const offFrame = on("frame", () => {
      if (isSeeking()) seekingDuringFrame = true;
    });
    for (const target of [35_000, 23_000, 17_500, 12_000, 9_000, 4_000, 0]) {
      seekingDuringFrame = false;
      seek(target);
      // Backward seek completes synchronously without needing rAF timer advance
      expect(isSeeking()).toBe(false);
      if (target > 0) expect(seekingDuringFrame).toBe(true);
      const ref = expected.get(target)!;
      expect(player().posMs).toBe(ref.posMs);
      expect(player().idx).toBe(ref.idx);
      expect(state.latest).toEqual(ref.latest);
    }
    offFrame();
  });

  it("avoids duplicate checkpoints across long gaps and preserves trip totals on backward seek", () => {
    const offTrip = initTrip();
    try {
      const gapSession: Session = {
        ...recording,
        marks: [],
        events: [],
        diagnostics: [],
        frames: [
          { t_ms: 0, values: { speed: 72, maf: 10, rpm: 2000 } },
          { t_ms: 5_000, values: { speed: 72, maf: 10, rpm: 2000 } },
          { t_ms: 10_000, values: { speed: 72, maf: 10, rpm: 2000 } },
          { t_ms: 15_000, values: { speed: 72, maf: 10, rpm: 2000 } },
          { t_ms: 300_000, values: { speed: 72, maf: 10, rpm: 2000 } }, // 285s gap
          { t_ms: 305_000, values: { speed: 72, maf: 10, rpm: 2000 } },
        ],
      };
      startPlayback("gap", gapSession);
      // Only one checkpoint for the 285s gap (at 20s) instead of 28 identical clones
      expect(player().checkpoints.map((c) => c.tMs)).toEqual([0, 10_000, 20_000]);

      seek(15_000);
      vi.advanceTimersByTime(10);
      const expectedDistAt15 = trip.distanceKm;
      expect(expectedDistAt15).toBeCloseTo(0.3, 4);

      seek(305_000);
      vi.advanceTimersByTime(10);
      seek(15_000);
      vi.advanceTimersByTime(10);
      expect(trip.distanceKm).toBeCloseTo(expectedDistAt15, 4);
      expect(trip.timeS).toBe(15);
    } finally {
      offTrip();
    }
  });
});

function timeline(seconds: number, values: (sec: number) => Record<string, number>): Session {
  const frames = Array.from({ length: seconds + 1 }, (_, sec) => ({ t_ms: sec * 1000, values: values(sec) }));
  return { ...recording, events: [], marks: [], frameKeys: undefined, frames };
}

async function go(sec: number) {
  seek(sec * 1000);
  await vi.advanceTimersByTimeAsync(5);
}

it("restores a single active occurrence at the recorded instant and isolates files", async () => {
  const off = initAlerts();
  try {
    const a = timeline(20, () => ({ rpm: 7000 }));
    startPlayback("A", a);
    for (const t of [10, 20, 10, 16]) {
      await go(t);
      expect(getActiveAlerts()).toHaveLength(1);
      expect(getAlertHistory()).toMatchObject([{ triggeredAt: 1000, clearedAt: null }]);
    }
    startPlayback("B", timeline(20, () => ({ rpm: 800 })));
    expect(getAlertHistory()).toEqual([]);
    startPlayback("A", a);
    expect(getAlertHistory()).toEqual([]);
  } finally { off(); }
});

it("drops stale findings immediately and permits a retry after failure", async () => {
  const found = [{ id: "only_at_20", severity: "ok" as const, values: {} }];
  startPlayback("A", timeline(20, () => ({ rpm: 800 })));
  const interpret = vi.mocked(api.interpretFrames);
  interpret.mockResolvedValueOnce(found);
  await go(20);
  expect(state.findings).toEqual(found);
  interpret.mockRejectedValueOnce(Error("offline"));
  seek(0);
  expect(state.findings).toEqual([]);
  expect(player().findingsStatus).toBe("pending");
  await vi.advanceTimersByTimeAsync(5);
  expect(player().findingsStatus).toBe("unavailable");
  await go(0);
  expect(player().findingsStatus).toBe("ready");
  let resolve!: (value: typeof found) => void;
  interpret.mockImplementationOnce(() => new Promise((done) => { resolve = done; }));
  await go(20);
  startPlayback("B", timeline(1, () => ({ rpm: 800 })));
  resolve(found);
  await vi.advanceTimersByTimeAsync(5);
  expect(state.findings).toEqual([]);
});

it("restores the whole running drive when seeking back into its middle", async () => {
  const finish = vi.spyOn(Drive.prototype, "finish");
  const off = initDriveSummary();
  try {
    startPlayback("A", timeline(220, (t) => t < 150 ? { rpm: 900, speed: 30 } : { rpm: 0, speed: 0 }));
    for (const t of [220, 120, 220]) await go(t);
    expect(finish.mock.results.map((r) => r.value?.runningS)).toEqual([149, 149]);
  } finally { off(); finish.mockRestore(); }
});

it("uses the actual age of each reply at and after the frame", () => {
  const session = { ...recording, frames: [{ t_ms: 5000, values: { speed: 40, rpm: 900 }, speed_age_ms: 800 }] };
  for (const [t_ms, ageMs] of [[5000, 800], [5300, 1100]]) {
    expect(faultSamples(session, { ...faults[0], t_ms })[0].ageMs).toBe(ageMs);
  }
  const timed = { ...session, frames: [{ ...session.frames[0], sample_ages_ms: [500, 800] }] };
  expect(faultSamples(timed, { ...faults[0], t_ms: 5300 })[1].ageMs).toBe(800);
});

it("categorizes the starting frame independently of field order, including after a seek", async () => {
  for (const start of [{ coolant_temp: 100, rpm: 900 }, { rpm: 900, coolant_temp: 100 }]) {
    startPlayback("A", timeline(20, (t): Record<string, number> => t === 0 ? { rpm: 0 } : t === 1 ? start : { rpm: 900, coolant_temp: 80 }));
    for (const t of [20, 10]) {
      await go(t);
      expect(state.minmax.running.coolant_temp).toEqual([80, 100]);
    }
  }
});

it("leaves fuel and RPM unavailable during precise mode in all consumers", async () => {
  const off = initTrip();
  try {
    const session = timeline(20, (t): Record<string, number> => t === 0 ? { speed: 50, rpm: 1800, fuel_rate: 12 } : { speed: 50 });
    for (const f of session.frames.slice(1)) f.precise = true;
    const tracker = new SessionDerivedTracker();
    const flows = session.frames.map((f) => tracker.push(f).calc_fuel_flow);
    expect(flows.slice(0, 2)).toEqual([12, undefined]);
    expect(logFromFrames(session.frames, (v) => v.fuel_rate).rows[1][1]).toBeNull();
    startPlayback("A", session);
    for (const t of [10, 20, 10]) {
      await go(t);
      expect(trip.fuelTimeS).toBe(0);
    }
  } finally { off(); }
});

it("uses recorded time for trim cells across speeds, pauses and checkpoints", async () => {
  const push = vi.spyOn(TrimMap.prototype, "push");
  initTrimCollector();
  try {
    for (const speed of [0.5, 1, 2, 4, 8]) {
      startPlayback("A", timeline(35, () => ({ rpm: 800, engine_load: 20, stft_b1: 20, ltft_b1: 5, closed_loop_b1: 1 })));
      setSpeed(speed);
      togglePlay();
      for (const t of [12, 24, 35, 20, 12]) {
        await go(t);
        expect((push.mock.instances.at(-1) as TrimMap).mean(0, 0)).toBe(t >= 20 ? 25 : undefined);
      }
    }
  } finally { push.mockRestore(); }
});

it("cancels long jumps without using unvisited checkpoint state", async () => {
  const session = timeline(3000, () => ({ rpm: 7000, fuel_rate: 12, speed: 60 }));
  const off = initTrip();
  const offAlerts = initAlerts();
  // Every batch of frames takes longer than one screen refresh.
  let now = performance.now();
  const clock = vi.spyOn(performance, "now").mockImplementation(() => now += 20);
  try {
    startPlayback("A", session);
    seek(3_000_000);
    vi.advanceTimersByTime(1);
    expect(isSeeking()).toBe(true);
    seek(2_000_000);
    expect(isSeeking()).toBe(true);
    await go(80);
    expect(trip.timeS).toBe(80);
    expect(getAlertHistory()).toHaveLength(1);
    await go(1000);
    expect(trip.timeS).toBe(1000);
    const expected = { ...trip };
    await go(80);
    seek(1_000_000);
    vi.advanceTimersByTime(1);
    expect(trip).toEqual(expected);
    expect(getAlertHistory()).toHaveLength(1);
    expect(isSeeking()).toBe(false);
  } finally { clock.mockRestore(); off(); offAlerts(); }
});

it("jumps through hours of recording in one refresh when the computer keeps up", () => {
  startPlayback("A", timeline(7200, () => ({ rpm: 800 })));
  seek(7_000_000);
  expect(isSeeking()).toBe(true);
  vi.advanceTimersByTime(17);
  expect(isSeeking()).toBe(false);
  expect(state.lastFrameT).toBe(7000);
});

it("restores a derived peak and rebuilds prior alerts after a rule edit", async () => {
  const off = initTrip();
  const offAlerts = initAlerts();
  const prefs = await import("./prefs");
  const original = prefs.profile().alerts;
  try {
    startPlayback("A", timeline(20,t => ({rpm:t < 5 ? 7000 : 900, fuel_rate:t===1?12:3})));
    await go(20);
    await go(10);
    expect(state.minmax.running.calc_fuel_flow).toEqual([3,12]);
    expect(state.history.get("calc_fuel_flow")?.v).toEqual([3,12,3,3,3,3,3,3,3,3,3]);
    await go(20);
    prefs.saveProfile({alerts:original.map(r=>r.key==="coolant_temp"?{...r,above:115}:r)});
    await go(10);
    expect(getAlertHistory().some(a=>a.key==="rpm")).toBe(true);
    expect(state.minmax.running.calc_fuel_flow).toEqual([3,12]);
  } finally { prefs.saveProfile({alerts:original}); off(); offAlerts(); }
});
