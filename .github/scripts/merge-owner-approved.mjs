import { readFile } from "node:fs/promises";
import { setTimeout as sleep } from "node:timers/promises";
import { resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { OWNER_LABEL, touchesGuarded } from "../../tools/check-rules.mjs";

const REQUIRED_CHECKS = ["CI aprovado", "Checklist do PR"];
const GITHUB_ACTIONS_APP = 15368;
const interval = 60_000;
const waitBudget = 50 * interval;

function approvalFrom(event, repository) {
  const { pull_request: pr, label, sender } = event;
  const owner = event.repository?.owner?.id;
  if (event.action !== "labeled" || label?.name !== OWNER_LABEL || !owner || sender?.id !== owner
      || pr?.base?.ref !== "main" || pr.base.repo?.full_name !== repository
      || !Number.isSafeInteger(label.id) || !Number.isSafeInteger(pr.number)
      || !/^[a-f0-9]{40}$/.test(pr.head?.sha ?? "")) return null;
  return { number: pr.number, sha: pr.head.sha, owner, labelId: label.id };
}

function currentVersion(pr, approval) {
  return pr.number === approval.number && pr.state === "open" && !pr.merged && pr.base?.ref === "main"
    && pr.head?.sha === approval.sha && pr.labels.some(({ id, name }) => id === approval.labelId && name === OWNER_LABEL);
}

async function latestLabel(api, path, labelId) {
  const events = await api.list(path);
  return events.filter(({ event, label }) => ["labeled", "unlabeled"].includes(event)
    && label?.name === OWNER_LABEL && (label.id === undefined || label.id === labelId))
    .sort((a, b) => Date.parse(b.created_at) - Date.parse(a.created_at) || b.id - a.id)[0];
}

function protectedMain(rules) {
  const contexts = new Set(rules.filter(({ type }) => type === "required_status_checks")
    .flatMap(({ parameters }) => parameters.required_status_checks)
    .filter(({ integration_id }) => integration_id === GITHUB_ACTIONS_APP)
    .map(({ context }) => context));
  return REQUIRED_CHECKS.every((name) => contexts.has(name));
}

async function checksPassed(api, sha) {
  const results = await Promise.all(REQUIRED_CHECKS.map((name) =>
    api.get("/commits/" + sha + "/check-runs?check_name=" + encodeURIComponent(name) + "&filter=latest&per_page=100")));
  return results.every(({ check_runs }, index) => {
    const latest = check_runs.filter(({ app, name, head_sha }) =>
      app?.id === GITHUB_ACTIONS_APP && name === REQUIRED_CHECKS[index] && head_sha === sha)
      .sort((a, b) => b.id - a.id)[0];
    return latest?.status === "completed" && latest.conclusion === "success";
  });
}

export async function integrateApproved(event, repository, api, { wait = sleep, attempts = Math.ceil(waitBudget / interval) + 1 } = {}) {
  const approval = approvalFrom(event, repository);
  if (!approval) return "Evento sem aprovação válida do dono.";
  const path = "/pulls/" + approval.number;
  const events = "/issues/" + approval.number + "/events";
  const pr = await api.get(path);
  if (!currentVersion(pr, approval)) return "A versão aprovada ou o rótulo mudou.";

  const original = await latestLabel(api, events, approval.labelId);
  if (original?.event !== "labeled" || original.actor?.id !== approval.owner) return "Rótulo sem aprovação atual do dono.";

  // A API do GitHub lista no máximo 3.000 arquivos por PR.
  if (pr.changed_files > 3000) return "PR grande demais para identificar todos os arquivos pela API.";
  const files = await api.list(path + "/files");
  if (files.length !== pr.changed_files || !touchesGuarded(files.flatMap(({ filename, previous_filename }) =>
    previous_filename ? [filename, previous_filename] : [filename]))) return "PR fora do fluxo de aprovação de regras.";

  for (let attempt = 0; attempt < attempts; attempt++) {
    if (attempt > 0) await wait(interval);
    const latest = await api.get(path);
    if (!currentVersion(latest, approval)) return "A versão aprovada ou o rótulo mudou.";
    if ((await latestLabel(api, events, approval.labelId))?.id !== original.id) return "A aprovação foi retirada ou substituída.";
    if (latest.draft || latest.mergeable !== true) continue;

    if (!protectedMain(await api.get("/rules/branches/main"))) {
      return "A main precisa exigir CI aprovado e Checklist do PR do GitHub Actions.";
    }
    if (!await checksPassed(api, approval.sha)) continue;
    const current = await api.get(path);
    if (!currentVersion(current, approval)) return "A versão aprovada ou o rótulo mudou.";
    if ((await latestLabel(api, events, approval.labelId))?.id !== original.id) return "A aprovação foi retirada ou substituída.";
    if (current.draft || current.mergeable !== true) continue;

    const { status, data } = await api.merge(path + "/merge", { sha: approval.sha, merge_method: "squash" });
    if (status === 409) return "O GitHub recusou o merge porque a versão mudou.";
    if (status === 405) continue; // Um check ou outra regra pode ter mudado após a leitura.
    if (status !== 200 || data?.merged !== true) throw new Error("GitHub recusou o merge (HTTP " + status + ").");
    return "Versão aprovada integrada por squash.";
  }
  return "O PR continua aberto. Confira as verificações antes de aplicar o rótulo de novo.";
}

function githubApi(base, repository, token) {
  if (!token || !repository) throw new Error("Faltam a credencial do GitHub App ou o repositório.");
  const repo = base + "/repos/" + repository;
  async function request(path, method = "GET", body) {
    const response = await fetch(repo + path, {
      method,
      redirect: "error",
      signal: AbortSignal.timeout(20_000),
      headers: {
        Accept: "application/vnd.github+json",
        Authorization: "Bearer " + token,
        "Content-Type": "application/json",
        "X-GitHub-Api-Version": "2022-11-28",
      },
      body: body && JSON.stringify(body),
    });
    return { status: response.status, data: response.ok ? await response.json() : null,
      more: /rel="next"/.test(response.headers.get("link") ?? "") };
  }
  async function get(path) {
    const result = await request(path);
    if (result.status !== 200) throw new Error("Falha ao consultar o GitHub (HTTP " + result.status + ").");
    return result.data;
  }
  async function list(path) {
    const items = [];
    for (let page = 1; ; page++) {
      const result = await request(path + "?per_page=100&page=" + page);
      if (result.status !== 200 || !Array.isArray(result.data)) {
        throw new Error("Falha ao listar dados do GitHub (HTTP " + result.status + ").");
      }
      items.push(...result.data);
      if (!result.more) return items;
    }
  }
  return { get, list, merge: (path, body) => request(path, "PUT", body) };
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const { GITHUB_EVENT_PATH, GITHUB_REPOSITORY, GITHUB_API_URL, GH_APP_TOKEN } = process.env;
  const event = JSON.parse(await readFile(GITHUB_EVENT_PATH, "utf8"));
  console.log(await integrateApproved(event, GITHUB_REPOSITORY, githubApi(GITHUB_API_URL, GITHUB_REPOSITORY, GH_APP_TOKEN)));
}
