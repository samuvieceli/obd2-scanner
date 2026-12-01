import { describe, expect, it } from "vitest";
import { plan } from "./verificar.mjs";

const names = (paths) => plan(paths).map(([n]) => n);

describe("npm run verificar", () => {
  it("documento: regras e testes da interface, sem Rust", () => {
    expect(names(["docs/COMO-USAR.md"])).toEqual(["Regras do projeto", "TypeScript", "Testes da interface e documentos"]);
  });
  it("núcleo Rust: testes do núcleo e do acesso da IA, sem interface", () => {
    expect(names(["crates/obd-core/src/elm.rs"])).toEqual(["Regras do projeto", "Núcleo Rust", "Acesso da IA"]);
  });
  it("só acesso da IA não roda o núcleo", () => {
    expect(names(["crates/obd-ai/src/lib.rs"])).toEqual(["Regras do projeto", "Acesso da IA"]);
  });
  it("workflow: só as regras", () => {
    expect(names([".github/workflows/ci.yml"])).toEqual(["Regras do projeto"]);
  });
});
