import { execFileSync } from "node:child_process";
import { resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { OWNER_LABEL, approvedPendingRows, touchesGuarded } from "./check-rules.mjs";

const ownerStatus = "Aprovação do dono";
const headPattern = /^[0-9a-f]{40}$/;
const pendingTable = /^docs\/(?:en\/)?PENDENCIAS\.md$/;

export function protectedChanges(files) {
  const names = (file) => [file.filename, file.previous_filename].filter(Boolean);
  return touchesGuarded(files.flatMap(names)) || files.some((file) =>
    names(file).some((name) => pendingTable.test(name)) &&
    (typeof file.patch !== "string" || approvedPendingRows(file.patch).length > 0));
}

export function ownerApproved(pr, comments, ownerId) {
  if (!headPattern.test(pr.head.sha) || !ownerId || !pr.labels.some((label) => label.name === OWNER_LABEL)) return false;
  const exact = "aprovo " + pr.head.sha;
  return comments.some((comment) => String(comment.user?.id) === String(ownerId)
    && comment.lastEditedAt === null && comment.body?.trim().toLowerCase() === exact);
}

export function reportApproval({ repo, number, ownerId, gh }) {
  if (!/^\d+$/.test(number)) throw new Error("Número do PR inválido.");
  const base = `repos/${repo}`;
  const pull = () => JSON.parse(gh(["api", `${base}/pulls/${number}`]));
  const pr = pull();
  if (pr.state !== "open" || pr.base.ref !== "main") return;
  const sha = pr.head.sha;
  if (!headPattern.test(sha)) throw new Error("SHA do PR inválido.");
  const report = (state, description) => gh(["api", "--method", "POST", `${base}/statuses/${sha}`,
    "-f", `state=${state}`, "-f", `context=${ownerStatus}`, "-f", `description=${description}`]);
  const pages = (endpoint) => JSON.parse(gh(["api", "--paginate", "--slurp", `${base}/${endpoint}?per_page=100`])).flat();
  report("pending", "Conferindo o SHA e o tipo de mudança.");
  const files = pages(`pulls/${number}/files`);
  if (files.length !== pr.changed_files) {
    report("failure", "A lista de arquivos do PR está incompleta.");
    throw new Error("A lista de arquivos do PR está incompleta.");
  }
  const guarded = protectedChanges(files);
  const comments = guarded ? pages(`issues/${number}/comments`) : [];
  const candidates = comments.filter((comment) => String(comment.user?.id) === String(ownerId)
    && comment.body?.trim().toLowerCase() === "aprovo " + sha);
  const originalComments = candidates.map((comment) => {
    const query = "query($id: ID!) { node(id: $id) { ... on IssueComment { body lastEditedAt } } }";
    const result = JSON.parse(gh(["api", "graphql", "-f", `query=${query}`, "-f", `id=${comment.node_id}`]));
    return { ...result.data?.node, user: comment.user };
  });
  const current = pull();
  if (current.head.sha !== sha || current.state !== "open"
      || current.base.ref !== pr.base.ref || current.base.sha !== pr.base.sha
      || current.changed_files !== pr.changed_files) return;
  if (!guarded) {
    report("success", "Este PR segue a integração normal.");
  } else if (ownerApproved(current, originalComments, ownerId)) {
    report("success", "O dono aprovou este SHA e aplicou o rótulo.");
  } else {
    report("failure", "Aguardando comentário do dono para este SHA e rótulo de aprovação.");
    console.log(`O dono pode aprovar com um comentário novo: Aprovo ${sha}`);
  }
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const { GITHUB_REPOSITORY: repo, PR_NUMBER: number, OWNER_ID: ownerId } = process.env;
  reportApproval({ repo, number, ownerId, gh: (args) =>
    execFileSync("gh", args, { encoding: "utf8", stdio: ["ignore", "pipe", "inherit"] }) });
}
