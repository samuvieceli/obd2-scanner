// Update an official draft through a verified staging draft. The previous
// draft remains available as a recovery copy until the owner no longer needs it.
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { basename, resolve } from "node:path";
import { fileURLToPath } from "node:url";

export function refreshDraft({ repo, tag, commit, run, packageDir, notes, gh }) {
  if (!/^v\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$/.test(tag) || !/^[0-9a-f]{40}$/.test(commit) ||
      !/^\d+-\d+$/.test(run)) throw new Error("Versão, commit ou execução inválidos.");
  const releaseApi = `repos/${repo}/releases`;
  const list = () => JSON.parse(gh(["api", "--paginate", "--slurp", `${releaseApi}?per_page=100`])).flat();
  const byTag = (wanted) => list().find((release) => release.tag_name === wanted);
  const get = (id) => JSON.parse(gh(["api", `${releaseApi}/${id}`]));
  const update = (id, fields) => JSON.parse(gh(["api", "--method", "PATCH", `${releaseApi}/${id}`, ...fields]));
  const version = tag.slice(1);
  const title = `OBD2 Scanner ${version}`;
  const files = [`OBD2-Scanner-${version}-Windows-instalador.exe`,
    `OBD2-Scanner-${version}-Windows-portatil.zip`, "SHA256SUMS.txt"]
    .map((file) => resolve(packageDir, file));
  const expected = files.map((file) => {
    const bytes = readFileSync(file);
    return { name: basename(file), size: bytes.length,
      digest: "sha256:" + createHash("sha256").update(bytes).digest("hex") };
  });
  const verified = (release) => release.draft && release.target_commitish === commit
    && release.assets.length === expected.length
    && expected.every((file) => release.assets.some((asset) => asset.state === "uploaded"
      && asset.name === file.name && asset.size === file.size && asset.digest === file.digest));

  const previous = byTag(tag);
  if (previous && !previous.draft) throw new Error(`A versão ${tag} já está publicada.`);
  if (previous && verified(previous)) return previous.html_url;

  const stagingTag = `revisao-${tag}-${run}`;
  const staged = JSON.parse(gh(["api", "--method", "POST", releaseApi,
    "-f", `tag_name=${stagingTag}`, "-f", `target_commitish=${commit}`,
    "-f", `name=Em preparação · ${title}`, "-F", "draft=true",
    "-F", `prerelease=${version.includes("-")}`, "-F", `body=@${notes}`]));
  gh(["release", "upload", stagingTag, "--repo", repo, ...files]);
  if (!verified(get(staged.id))) throw new Error("A API não confirmou os três arquivos e seus hashes.");

  if (byTag(tag)?.id !== previous?.id) throw new Error("A versão mudou durante o preparo.");
  if (previous) {
    if (!get(previous.id).draft) throw new Error(`A versão ${tag} foi publicada durante o preparo.`);
    // Keep all assets and notes on GitHub. No existing release is deleted.
    update(previous.id, ["-f", `tag_name=recuperacao-${tag}-${previous.id}`,
      "-f", `name=Cópia de recuperação · ${title}`]);
  }
  try {
    const current = update(staged.id, ["-f", `tag_name=${tag}`, "-f", `name=${title}`]);
    if (!verified(current) || current.tag_name !== tag) throw new Error("GitHub não confirmou a troca do rascunho.");
    return current.html_url;
  } catch (error) {
    try {
      const current = byTag(tag);
      if (current?.id === staged.id && verified(current)) return current.html_url;
      if (previous && !current && get(previous.id).draft) {
        update(previous.id, ["-f", `tag_name=${tag}`, "-f", `name=${previous.name ?? title}`]);
      }
    } catch {
      if (previous) {
        throw new Error(`Falha na troca. O rascunho anterior pode ser recuperado pela release ${previous.id}.`, { cause: error });
      }
    }
    throw error;
  }
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const { GITHUB_REPOSITORY: repo, TAG: tag, COMMIT: commit, GITHUB_RUN_ID, GITHUB_RUN_ATTEMPT } = process.env;
  const url = refreshDraft({ repo, tag, commit, run: `${GITHUB_RUN_ID}-${GITHUB_RUN_ATTEMPT}`,
    packageDir: "dist-release", notes: `docs/release-notes/${tag}.md`,
    gh: (args) => execFileSync("gh", args, { encoding: "utf8", stdio: ["ignore", "pipe", "inherit"] }),
  });
  console.log(`Rascunho confirmado para ${tag} no commit ${commit}: ${url}`);
}
