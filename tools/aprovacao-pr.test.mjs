import { describe, expect, it } from "vitest";
import { ownerApproved, protectedChanges, reportApproval } from "./aprovacao-pr.mjs";

const sha = "a".repeat(40);
const pr = { state: "open", base: { ref: "main", sha: "c".repeat(40) }, head: { sha },
  labels: [{ name: "aprovado-pelo-dono" }], changed_files: 1 };
const owner = (body) => ({ user: { id: 42 }, body, node_id: "comment-id", lastEditedAt: null });
const ctx = { repo: "owner/scanner", number: "5", ownerId: 42 };

describe("aprovação do dono", () => {
  it("reconhece caminhos protegidos, renomeações e pendências aprovadas", () => {
    expect(protectedChanges([{ filename: "src/precheck.ts" }])).toBe(false);
    expect(protectedChanges([{ filename: "tools/aprovacao-pr.mjs" }])).toBe(true);
    expect(protectedChanges([{ filename: "docs/check.yml", previous_filename: ".github/workflows/ci.yml" }])).toBe(true);
    expect(protectedChanges([{ filename: "docs/PENDENCIAS.md", patch: "+| Teste | aprovada |" }])).toBe(true);
    expect(protectedChanges([{ filename: "docs/en/PENDENCIAS.md", patch: "+| Test | pending |" }])).toBe(false);
    expect(protectedChanges([{ filename: "docs/en/PENDENCIAS.md" }])).toBe(true);
  });
  it("exige rótulo, conta do dono e SHA completo na mesma revisão", () => {
    expect(ownerApproved(pr, [owner("Aprovo " + sha)], 42)).toBe(true);
    expect(ownerApproved(pr, [{ user: { id: 5 }, body: "Aprovo " + sha }], 42)).toBe(false);
    expect(ownerApproved(pr, [owner("Aprovo " + sha.slice(0, 12))], 42)).toBe(false);
    expect(ownerApproved(pr, [owner("Aprovo " + "b".repeat(40))], 42)).toBe(false);
    expect(ownerApproved(pr, [{ ...owner("Aprovo " + sha), lastEditedAt: "2026-12-10T12:00:00Z" }], 42)).toBe(false);
    expect(ownerApproved({ ...pr, labels: [] }, [owner("Aprovo " + sha)], 42)).toBe(false);
  });
  it("não confirma o SHA anterior quando o PR muda durante a consulta", () => {
    const states = [];
    let reads = 0;
    const gh = (args) => {
      if (args[2] === "POST") {
        states.push(args.find((arg) => arg.startsWith("state=")));
        return "";
      }
      if (args[1].endsWith("/pulls/5")) {
        reads += 1;
        return JSON.stringify(reads === 1 ? pr : { ...pr, head: { sha: "b".repeat(40) } });
      }
      return JSON.stringify([[{ filename: "src/precheck.ts" }]]);
    };
    reportApproval({ ...ctx, gh });
    expect(states).toEqual(["state=pending"]);
  });
  it("registra resultado no SHA e nunca aprova uma lista incompleta de arquivos", () => {
    const states = [];
    const mock = (files, comments) => (args) => {
      if (args[2] === "POST") {
        expect(args[3].endsWith("/statuses/" + sha)).toBe(true);
        states.push(args.find((arg) => arg.startsWith("state=")));
        return "";
      }
      if (args[1] === "graphql") return JSON.stringify({ data: { node: comments[0] } });
      if (args[1].endsWith("/pulls/5")) return JSON.stringify(pr);
      if (args.at(-1).includes("/files?")) return JSON.stringify([files]);
      return JSON.stringify([comments]);
    };
    reportApproval({ ...ctx, gh: mock([{ filename: ".github/workflows/ci.yml" }], [owner("Aprovo " + sha)]) });
    expect(states.splice(0)).toEqual(["state=pending", "state=success"]);
    reportApproval({ ...ctx, gh: mock([{ filename: ".github/workflows/ci.yml" }], []) });
    expect(states.splice(0)).toEqual(["state=pending", "state=failure"]);
    expect(() => reportApproval({ ...ctx, gh: mock([], []) })).toThrow("incompleta");
    expect(states).toEqual(["state=pending", "state=failure"]);
  });
});
