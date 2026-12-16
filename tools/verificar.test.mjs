import { describe, expect, it } from "vitest";
import { plan } from "./verificar.mjs";

const names = (paths, platform = "linux") => plan(paths, platform).map(([n]) => n);

describe("npm run verificar", () => {
  it("documento: regras e testes da interface, sem Rust", () => {
    expect(names(["docs/COMO-USAR.md"])).toEqual(["Regras do projeto", "TypeScript", "Testes da interface e documentos"]);
  });
  it("núcleo Rust: testes do núcleo, acesso da IA, teste de velocidade e descoberta de PIDs, sem interface", () => {
    expect(names(["crates/obd-core/src/elm.rs"], "linux")).toEqual(["Regras do projeto", "Núcleo Rust", "Acesso da IA", "Teste de velocidade", "Descoberta de PIDs", "Formatação do Rust"]);
    expect(names(["crates/obd-core/src/elm.rs"], "win32")).toEqual(["Regras do projeto", "Núcleo Rust", "Acesso da IA", "Teste de velocidade", "Descoberta de PIDs", "App Windows", "Formatação do Rust"]);
  });
  it("só acesso da IA não roda o núcleo", () => {
    expect(names(["crates/obd-ai/src/lib.rs"], "linux")).toEqual(["Regras do projeto", "Acesso da IA", "Formatação do Rust"]);
  });
  it("ferramenta de teste de velocidade roda só seus testes", () => {
    expect(names(["crates/obd-teste-velocidade/src/lib.rs"], "linux")).toEqual(["Regras do projeto", "Teste de velocidade", "Formatação do Rust"]);
  });
  it("ferramenta de descoberta de PIDs roda só seus testes", () => {
    expect(names(["crates/obd-descoberta-did/src/lib.rs"], "linux")).toEqual(["Regras do projeto", "Descoberta de PIDs", "Formatação do Rust"]);
  });
  it("app Rust roda no Windows e avisa fora dele", () => {
    expect(names(["src-tauri/src/lib.rs"], "linux")).toEqual(["Regras do projeto", "Formatação do Rust"]);
    expect(plan(["src-tauri/src/lib.rs"], "win32")).toEqual([
      ["Regras do projeto", "node", ["tools/check-rules.mjs"]],
      ["App Windows", "cargo", ["test", "-p", "obd2-scanner", "--lib"]],
      ["Formatação do Rust", "cargo", ["fmt", "--all", "--check"]],
    ]);
  });
  it("interface (src/) e configs de teste/build incluem typecheck, Vitest e build quando aplicável", () => {
    expect(names(["src/main.ts"])).toEqual(["Regras do projeto", "TypeScript", "Testes da interface e documentos", "Build da interface"]);
    expect(names(["vite.config.ts"])).toEqual(["Regras do projeto", "TypeScript", "Testes da interface e documentos", "Build da interface"]);
    expect(names(["vitest.config.ts"])).toEqual(["Regras do projeto", "TypeScript", "Testes da interface e documentos"]);
    expect(names(["crates/obd-core/tests/fixtures/fuel_and_limits_vectors.json"], "linux")).toEqual([
      "Regras do projeto",
      "TypeScript",
      "Testes da interface e documentos",
      "Núcleo Rust",
      "Acesso da IA",
      "Teste de velocidade",
      "Descoberta de PIDs",
    ]);
  });
  it("workflow principal e toolchain: todos os pacotes Rust são verificados", () => {
    expect(names([".github/workflows/ci.yml"], "linux")).toEqual(["Regras do projeto", "Núcleo Rust", "Acesso da IA", "Teste de velocidade", "Descoberta de PIDs"]);
    expect(names(["rust-toolchain.toml"], "linux")).toEqual(["Regras do projeto", "Núcleo Rust", "Acesso da IA", "Teste de velocidade", "Descoberta de PIDs"]);
    expect(names(["rust-toolchain.toml"], "win32")).toEqual(["Regras do projeto", "Núcleo Rust", "Acesso da IA", "Teste de velocidade", "Descoberta de PIDs", "App Windows"]);
  });
});
