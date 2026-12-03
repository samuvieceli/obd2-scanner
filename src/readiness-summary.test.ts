import { describe, expect, it } from "vitest";
import type { Readiness } from "./api";
import { readinessSummary } from "./readiness-summary";

const base: Readiness = {
  mil_on: false,
  dtc_count: 0,
  compression_ignition: false,
  monitors: [
    { key: "catalyst", state: "complete" },
    { key: "evap", state: "complete" },
    { key: "egr", state: "not_supported" },
  ],
};

describe("resumo da prontidão", () => {
  it("pronto quando tudo que o carro suporta está completo", () => {
    expect(readinessSummary(base)).toEqual({ verdict: "ready", total: 2, done: 2, incomplete: [] });
  });
  it("espera quando há monitor incompleto, ignorando os não suportados", () => {
    const r = { ...base, monitors: [...base.monitors, { key: "o2_sensor", state: "incomplete" as const }] };
    expect(readinessSummary(r)).toEqual({ verdict: "wait", total: 3, done: 2, incomplete: ["o2_sensor"] });
  });
  it("falha quando a luz está acesa ou há códigos, mesmo com tudo completo", () => {
    expect(readinessSummary({ ...base, mil_on: true }).verdict).toBe("fault");
    expect(readinessSummary({ ...base, dtc_count: 1 }).verdict).toBe("fault");
  });
  it("desconhecido quando nada é suportado", () => {
    expect(readinessSummary({ ...base, monitors: [{ key: "egr", state: "not_supported" }] }).verdict).toBe("unknown");
  });
});
