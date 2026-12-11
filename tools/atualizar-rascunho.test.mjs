import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { createHash } from "node:crypto";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, join } from "node:path";
import { refreshDraft } from "./atualizar-rascunho.mjs";

const tag = "v1.2.3";
const commit = "a".repeat(40);
const release = (id, tag_name, fields = {}) => ({
  id, tag_name, target_commitish: "b".repeat(40), assets: [], draft: true,
  name: tag_name, html_url: `https://example.invalid/${id}`, ...fields,
});

function github(previous, fail = "") {
  const releases = [previous];
  let id = 1;
  const fields = (args) => Object.fromEntries(args
    .flatMap((arg, i) => args[i - 1] === "-f" ? [arg.split(/=(.*)/s).slice(0, 2)] : []));
  const gh = (args) => {
    if (args[0] === "release") {
      if (fail === "upload") throw new Error("upload interrupted");
      const candidate = releases.find((r) => r.tag_name === args[2]);
      candidate.assets = args.slice(5).map((path) => {
        const buf = readFileSync(path);
        return { name: basename(path), size: buf.length, state: "uploaded",
          digest: "sha256:" + createHash("sha256").update(buf).digest("hex") };
      });
      if (fail === "digest") candidate.assets[0].digest = "incorrect";
      return "";
    }
    if (args.includes("--slurp")) return JSON.stringify([releases]);
    if (args[2] === "POST") {
      const values = fields(args);
      const next = release(++id, values.tag_name, values);
      releases.push(next);
      return JSON.stringify(next);
    }
    if (args[2] === "PATCH") {
      const selected = releases.find((r) => r.id === Number(args[3].split("/").at(-1)));
      const values = fields(args);
      if (fail === "promote" && selected.id !== 1 && values.tag_name === tag) throw new Error("promotion interrupted");
      Object.assign(selected, values);
      if (fail === "response" && selected.id !== 1 && values.tag_name === tag) throw new Error("response lost");
      return JSON.stringify(selected);
    }
    return JSON.stringify(releases.find((r) => r.id === Number(args[1].split("/").at(-1))));
  };
  return { gh, releases, recover: () => { fail = ""; } };
}

let directory;
beforeEach(() => {
  directory = mkdtempSync(join(tmpdir(), "obd-release-"));
  for (const file of ["OBD2-Scanner-1.2.3-Windows-instalador.exe", "OBD2-Scanner-1.2.3-Windows-portatil.zip", "SHA256SUMS.txt"]) {
    writeFileSync(join(directory, file), file);
  }
});
afterEach(() => rmSync(directory, { recursive: true, force: true }));
const prepare = (gh, run = "10-1") => refreshDraft({ repo: "example/scanner", tag, commit, run,
  packageDir: directory, notes: join(directory, "notas.md"), gh });

describe("atualização do rascunho oficial", () => {
  it.each(["upload", "digest", "promote"])("mantém o anterior e permite retomar depois de falha em %s", (failure) => {
    const previous = release(1, tag, { assets: [{ name: "old.zip" }], body: "old notes" });
    const api = github(previous, failure);
    expect(() => prepare(api.gh)).toThrow();
    expect(previous.tag_name).toBe(tag);
    expect(previous.draft).toBe(true);
    expect(previous.body).toBe("old notes");
    expect(previous.assets).toEqual([{ name: "old.zip" }]);

    api.recover();
    expect(prepare(api.gh, "10-2")).toBe("https://example.invalid/3");
    expect(previous.tag_name).toBe("recuperacao-v1.2.3-1");
    const current = api.releases.find((r) => r.tag_name === tag);
    expect(current.draft).toBe(true);
    expect(current.target_commitish).toBe(commit);
    expect(current.assets).toHaveLength(3);
    expect(prepare(api.gh, "10-3")).toBe(current.html_url);
    expect(api.releases).toHaveLength(3);
  });
  it("reconhece a troca concluída quando a resposta é perdida", () => {
    const previous = release(1, tag);
    const api = github(previous, "response");
    expect(prepare(api.gh)).toBe("https://example.invalid/2");
    expect(previous.tag_name).toBe("recuperacao-v1.2.3-1");
    expect(api.releases.find((r) => r.tag_name === tag).assets).toHaveLength(3);
  });
  it("preserva a versão publicada", () => {
    const published = release(1, tag, { draft: false });
    const api = github(published);
    expect(() => prepare(api.gh)).toThrow(/já está publicada/);
    expect(api.releases).toEqual([published]);
  });
});
