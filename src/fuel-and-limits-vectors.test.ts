import { describe, expect, it, vi } from "vitest";
import fixture from "../crates/obd-core/tests/fixtures/fuel_and_limits_vectors.json";
import {
  blend,
  isDieselFuel,
  isValidFuel,
  lookupFuelProps,
  type FuelRegion,
  type FuelType,
} from "./fuels";
import {
  fuelReading,
  instantEconomy,
  recordingValues,
  validFuelSnapshot,
  type FuelSnapshot,
} from "./fuel-calculation";
import { TrimMap } from "./trims";
import type { LiveFrame } from "./api";

const parseNum = (v: unknown): number | undefined => {
  if (v === null || v === undefined) return undefined;
  if (typeof v === "number") return v;
  if (v === "NaN") return Number.NaN;
  if (v === "Infinity") return Number.POSITIVE_INFINITY;
  if (v === "-Infinity") return Number.NEGATIVE_INFINITY;
  throw new Error(`unexpected token: ${String(v)}`);
};

describe("vetores compartilhados de combustível, filtragem e limites (4A1)", () => {
  it("alinha blend, aliases Rust/TS, mistura não finita e combustível desconhecido", () => {
    const tol: number = fixture.tol;
    for (const c of fixture.blend_cases) {
      const a = { afr: c.a[0], density: c.a[1], lhv: c.a[2] };
      const b = { afr: c.b[0], density: c.b[1], lhv: c.b[2] };
      const got = blend(a, b, parseNum(c.pct)!);
      expect(Math.abs(got.afr - c.expected[0]), `blend.${c.name}.afr`).toBeLessThanOrEqual(tol);
      expect(Math.abs(got.density - c.expected[1]), `blend.${c.name}.density`).toBeLessThanOrEqual(tol);
      expect(Math.abs(got.lhv - c.expected[2]), `blend.${c.name}.lhv`).toBeLessThanOrEqual(tol);
    }

    for (const c of fixture.fuel_cases) {
      expect(isValidFuel(c.id), `valid.${c.id}`).toBe(c.valid);
      expect(isDieselFuel(c.id), `diesel.${c.id}`).toBe(c.diesel);
      const got = lookupFuelProps(c.id, parseNum(c.ethanol), c.region as FuelRegion);
      if (c.props === null) {
        expect(got, `props.${c.id}`).toBeUndefined();
      } else {
        expect(got, `props.${c.id}`).toBeDefined();
        expect(Math.abs(got!.afr - c.props[0]), `fuel.${c.id}.afr`).toBeLessThanOrEqual(tol);
        expect(Math.abs(got!.density - c.props[1]), `fuel.${c.id}.density`).toBeLessThanOrEqual(tol);
        expect(Math.abs(got!.lhv - c.props[2]), `fuel.${c.id}.lhv`).toBeLessThanOrEqual(tol);
      }
    }
  });

  it("alinha fuelReading, instantEconomy e filtros de gravação com os vetores do núcleo", () => {
    const tol: number = fixture.tol;
    for (const c of fixture.reading_cases) {
      const vals: Record<string, number> = {};
      for (const [k, raw] of Object.entries(c.v)) {
        const n = parseNum(raw);
        if (n !== undefined) vals[k] = n;
      }
      const snap: FuelSnapshot | undefined = c.s
        ? {
            fuel: c.s.fuel as FuelType,
            fuelRegion: c.s.region as FuelRegion,
            displacementL: parseNum(c.s.disp) ?? null,
            volumetricEff: parseNum(c.s.ve) ?? null,
            turbo: c.s.turbo,
            allowMap: c.s.allowMap,
            mafFactor: parseNum(c.s.mafFactor)!,
            mafCalibrated: false,
            mapCalibrated: false,
          }
        : undefined;
      const got = fuelReading(vals, snap);
      if (c.expected === null) {
        expect(got, `reading.${c.name}`).toBeUndefined();
      } else {
        expect(got, `reading.${c.name}`).toBeDefined();
        expect(got!.method, `reading.${c.name}.method`).toBe(c.expected.method);
        expect(Math.abs(got!.lph - c.expected.lph), `reading.${c.name}.lph`).toBeLessThanOrEqual(tol);
      }
    }

    for (const c of fixture.economy_cases) {
      const got = instantEconomy(parseNum(c.lph), parseNum(c.speed));
      if (c.expected === null) expect(got, `economy.${c.name}`).toBeUndefined();
      else expect(Math.abs(got! - c.expected), `economy.${c.name}`).toBeLessThanOrEqual(tol);
    }

    // Filters: empty, duplicated missing keys, non-finite values, and snapshot validation.
    const next = recordingValues();
    expect(next({ t_ms: 0, values: { maf: 10, rpm: Number.NaN }, missing: [] })).toEqual({ maf: 10 });
    expect(next({ t_ms: 500, values: {}, missing: ["maf", "maf"] })).toEqual({});
    expect(
      validFuelSnapshot({
        fuel: "e32" as FuelType,
        fuelRegion: "br",
        displacementL: 1.6,
        volumetricEff: 0.85,
        mafFactor: 1,
        mafCalibrated: false,
        mapCalibrated: false,
      }),
    ).toBe(true);
    expect(
      validFuelSnapshot({
        fuel: "gasoline",
        fuelRegion: "br",
        displacementL: 1.6,
        volumetricEff: 0.85,
        mafFactor: 0,
        mafCalibrated: false,
        mapCalibrated: false,
      }),
    ).toBe(false);
  });

  it("verifica fronteiras exatas de 400, 500 e 1.400 rpm preservando diferenças intencionais", async () => {
    for (const [rpm, running] of fixture.rpm_boundaries.trims_running_400 as [number, boolean][]) {
      const map = new TrimMap();
      map.push({ t: 0, rpm, load: 35, stft: 1, ltft: 2, closedLoop: 1 });
      expect(map.used > 0, `trims_running_${rpm}`).toBe(running);
    }

    for (const [rpm, dfco] of fixture.rpm_boundaries.trims_dfco_1400 as [number, boolean][]) {
      const map = new TrimMap();
      map.push({ t: 0, rpm, load: 5, stft: 1, ltft: 2, closedLoop: 1 });
      expect(map.skipped > 0, `trims_dfco_${rpm}`).toBe(dfco);
    }

    const baseSnap: FuelSnapshot = {
      fuel: "gasoline",
      fuelRegion: "br",
      displacementL: null,
      volumetricEff: null,
      allowMap: false,
      mafFactor: 1,
      mafCalibrated: false,
      mapCalibrated: false,
    };
    for (const [rpm, cut] of fixture.rpm_boundaries.consumption_dfco_1400 as [number, boolean][]) {
      const reading = fuelReading({ rpm, maf: 12, engine_load: 5 }, baseSnap);
      expect(reading?.lph === 0, `consumption_dfco_${rpm}`).toBe(cut);
    }

    for (const [rpm, fires] of fixture.rpm_boundaries.battery_alert_500 as [number, boolean][]) {
      vi.resetModules();
      const mem = new Map<string, string>();
      vi.stubGlobal("localStorage", {
        getItem: (k: string) => mem.get(k) ?? null,
        setItem: (k: string, v: string) => void mem.set(k, v),
      });
      vi.doMock("./ui", () => ({ toast: vi.fn(), fmtValue: (_k: string, v: number) => String(v), unitOf: () => "" }));
      const store = await import("./store");
      const alerts = await import("./alerts");
      alerts.initAlerts();
      store.state.connection = "connected";
      for (let i = 1; i <= 4; i++) {
        store.pushFrame({ t_ms: i * 1000, values: { rpm, battery_voltage: 11.2 }, missing: [], deferred: [], rate_hz: 1 } as unknown as LiveFrame);
      }
      expect(alerts.activeAlerts.has("battery_voltage"), `battery_alert_${rpm}`).toBe(fires);
      vi.doUnmock("./ui");
      vi.unstubAllGlobals();
    }
  });
});
