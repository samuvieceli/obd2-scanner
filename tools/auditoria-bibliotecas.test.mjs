import { describe, expect, it } from "vitest";
import { complete, fingerprint, issueBody, npmFindings, rustFindings } from "./auditoria-bibliotecas.mjs";

const rust = {
  vulnerabilities: { list: [{ advisory: { id: "RUSTSEC-1", title: "Falha" }, package: { name: "a", version: "1.0.0" } }] },
  warnings: { unmaintained: [{ advisory: { id: "RUSTSEC-2", title: "Sem manutenção" }, package: { name: "b", version: "2.0.0" } }] },
};
const npm = { vulnerabilities: { vite: { name: "vite", range: "<7.1", severity: "high" } } };

describe("auditoria semanal das bibliotecas (F-7)", () => {
  it("junta alertas e avisos do Rust e os alertas do npm", () => {
    expect(rustFindings(rust).map((f) => f.id)).toEqual(["RUSTSEC-1", "RUSTSEC-2"]);
    expect(npmFindings(npm)).toEqual([{ id: "npm:vite@<7.1", pkg: "vite", severity: "high" }]);
    expect(rustFindings(null)).toEqual([]);
    expect(npmFindings({})).toEqual([]);
  });

  it("a impressão não depende da ordem e o aviso começa por ela", () => {
    const r = rustFindings(rust);
    const n = npmFindings(npm);
    expect(fingerprint([...r].reverse(), n)).toBe(fingerprint(r, n));
    const body = issueBody(r, n);
    expect(body.split("\n")[0]).toBe(`Impressão: ${fingerprint(r, n)}`);
    expect(body).toContain("`vite`: gravidade high");
  });

  it("relatório que não veio inteiro é erro, não \"nenhum alerta\"", () => {
    expect(complete(rust, npm)).toEqual([]);
    expect(complete({ vulnerabilities: { list: [] } }, { vulnerabilities: {} })).toEqual([]);
    expect(complete(null, npm)).toHaveLength(1);
    expect(complete(rust, { error: { code: "ENOLOCK" } })).toHaveLength(1);
  });
});
