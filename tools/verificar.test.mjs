import { describe, expect, it } from "vitest";
import { plan } from "./verificar.mjs";

const names = (paths, platform = "linux") => plan(paths, platform).map(([n]) => n);

describe("npm run verificar", () => {
  it("documento: regras e testes da interface, sem Rust", () => {
    expect(names(["docs/COMO-USAR.md"])).toEqual(["Regras do projeto", "TypeScript", "Testes da interface e documentos"]);
  });
  it("núcleo Rust: testes do núcleo, acesso da IA, teste de velocidade e descoberta de PIDs, sem interface", () => {
    expect(names(["crates/obd-core/src/elm.rs"], "linux")).toEqual(["Regras do projeto", "Núcleo Rust", "Acesso da IA", "Teste de velocidade", "Descoberta de PIDs"]);
    expect(names(["crates/obd-core/src/elm.rs"], "win32")).toEqual(["Regras do projeto", "Núcleo Rust", "Acesso da IA", "Teste de velocidade", "Descoberta de PIDs", "App Windows"]);
  });
  it("só acesso da IA não roda o núcleo", () => {
    expect(names(["crates/obd-ai/src/lib.rs"], "linux")).toEqual(["Regras do projeto", "Acesso da IA"]);
  });
  it("ferramenta de teste de velocidade roda só seus testes", () => {
    expect(names(["crates/obd-teste-velocidade/src/lib.rs"], "linux")).toEqual(["Regras do projeto", "Teste de velocidade"]);
  });
  it("ferramenta de descoberta de PIDs roda só seus testes", () => {
    expect(names(["crates/obd-descoberta-did/src/lib.rs"], "linux")).toEqual(["Regras do projeto", "Descoberta de PIDs"]);
  });
  it("app Rust roda no Windows e avisa fora dele", () => {
    expect(names(["src-tauri/src/lib.rs"], "linux")).toEqual(["Regras do projeto"]);
    expect(plan(["src-tauri/src/lib.rs"], "win32")).toEqual([
      ["Regras do projeto", "node", ["tools/check-rules.mjs"]],
      ["App Windows", "cargo", ["test", "-p", "obd2-scanner", "--lib"]],
    ]);
  });
  it("workflow principal e toolchain: as duas ferramentas são verificadas", () => {
    expect(names([".github/workflows/ci.yml"])).toEqual(["Regras do projeto", "Teste de velocidade", "Descoberta de PIDs"]);
    expect(names(["rust-toolchain.toml"])).toEqual(["Regras do projeto", "Teste de velocidade", "Descoberta de PIDs"]);
  });
});
