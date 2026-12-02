import { describe, expect, it, vi } from "vitest";
import { integrateApproved } from "../.github/scripts/merge-owner-approved.mjs";

const repository = "samuvieceli/obd2-scanner";
const sha = "a".repeat(40);
const label = { id: 1, name: "aprovado-pelo-dono" };
const owner = { id: 123 };
const checks = ["CI aprovado", "Checklist do PR"];

function fixture() {
  const pr = {
    number: 42,
    head: { sha },
    base: { ref: "main", repo: { full_name: repository } },
    state: "open",
    mergeable: true,
    draft: false,
    labels: [label],
    changed_files: 1,
  };
  const event = {
    action: "labeled",
    sender: owner,
    repository: { owner },
    pull_request: structuredClone(pr),
    label,
  };
  const state = {
    checkConclusion: "success",
    integrationId: 15368,
    files: [{ filename: "AGENTS.md" }],
    labels: [{ id: 10, actor: owner, label: { name: label.name }, event: "labeled", created_at: "2026-12-02T10:00:00Z" }],
  };
  const api = {
    get: vi.fn(async (path) => {
      if (path === "/pulls/42") return structuredClone(pr);
      if (path === "/rules/branches/main") {
        return [{
          type: "required_status_checks",
          parameters: { required_status_checks: checks.map((context) => ({ context, integration_id: state.integrationId })) },
        }];
      }
      if (path.startsWith("/commits/" + sha + "/check-runs?")) {
        const name = new URL(path, "https://api.github.com").searchParams.get("check_name");
        return { check_runs: [
          { id: 2, name, head_sha: sha, app: { id: 15368 }, status: "completed", conclusion: state.checkConclusion },
          { id: 1, name, head_sha: sha, app: { id: 15368 }, status: "completed", conclusion: "failure" },
        ] };
      }
      throw new Error("Consulta inesperada: " + path);
    }),
    list: vi.fn(async (path) => {
      if (path === "/issues/42/events") return structuredClone(state.labels);
      if (path === "/pulls/42/files") return state.files;
      throw new Error("Consulta inesperada: " + path);
    }),
    merge: vi.fn(async () => ({ status: 200, data: { merged: true } })),
  };
  const run = (wait = vi.fn()) => integrateApproved(event, repository, api, { attempts: 2, wait });
  return { api, event, pr, run, state };
}

describe("merge da versão aprovada pelo dono", () => {
  it("integra a versão já verde por squash, inclusive ao renomear um arquivo protegido", async () => {
    const { api, run, state } = fixture();
    state.files = [{ filename: "arquivado.md", previous_filename: "AGENTS.md" }];
    await run();
    expect(api.merge).toHaveBeenCalledExactlyOnceWith("/pulls/42/merge", { sha, merge_method: "squash" });
  });

  it("espera o CI e mantém a autorização durante a espera", async () => {
    const { api, run, state } = fixture();
    state.checkConclusion = "pending";
    const wait = vi.fn(() => { state.checkConclusion = "success"; });
    await run(wait);
    expect(wait).toHaveBeenCalledOnce();
    expect(api.merge).toHaveBeenCalledOnce();
  });

  it.each(["outra conta", "outro rótulo", "outro repositório"])("ignora aprovação de %s", async (scenario) => {
    const { api, event, run } = fixture();
    if (scenario === "outra conta") event.sender = { id: 999 };
    if (scenario === "outro rótulo") event.label = { id: 2, name: "docs" };
    if (scenario === "outro repositório") event.pull_request.base.repo.full_name = "outro/repositorio";
    await run();
    expect(api.get).not.toHaveBeenCalled();
    expect(api.merge).not.toHaveBeenCalled();
  });

  it.each(["checagem falhou", "rótulo retirado", "nova versão", "rascunho", "conflito", "PR comum", "proteção removida"])(
    "mantém o PR aberto quando %s", async (scenario) => {
      const { api, pr, run, state } = fixture();
      if (scenario === "checagem falhou") state.checkConclusion = "failure";
      if (scenario === "rótulo retirado") pr.labels = [];
      if (scenario === "nova versão") pr.head.sha = "b".repeat(40);
      if (scenario === "rascunho") pr.draft = true;
      if (scenario === "conflito") pr.mergeable = false;
      if (scenario === "PR comum") state.files = [{ filename: "src/main.ts" }];
      if (scenario === "proteção removida") state.integrationId = null;
      await run();
      expect(api.merge).not.toHaveBeenCalled();
    },
  );

  it("encerra a aprovação antiga quando o rótulo é retirado e reaplicado durante a espera", async () => {
    const { api, pr, run, state } = fixture();
    pr.mergeable = null;
    await run(() => {
      const [original] = state.labels;
      state.labels.push(
        { ...original, id: 11, event: "unlabeled" },
        { ...original, id: 12, event: "labeled" },
      );
      pr.mergeable = true;
    });
    expect(api.merge).not.toHaveBeenCalled();
  });

  it("aceita a recusa do GitHub quando a versão muda no instante do merge", async () => {
    const { api, run } = fixture();
    api.merge.mockResolvedValueOnce({ status: 409, data: null });
    expect(await run()).toContain("versão mudou");
    expect(api.merge).toHaveBeenCalledExactlyOnceWith("/pulls/42/merge", { sha, merge_method: "squash" });
  });
});
