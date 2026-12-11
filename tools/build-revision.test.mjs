import { execFileSync } from "node:child_process";
import { resolveConfig } from "vite";
import { afterEach, expect, it, vi } from "vitest";

const head = execFileSync("git", ["rev-parse", "HEAD"], { encoding: "utf8" }).trim();

afterEach(() => vi.unstubAllEnvs());

it.each([
  ["true", head.slice(0, 12)],
  ["false", ""],
])("embeds the checked-out revision only for GitHub Actions (%s)", async (actions, revision) => {
  vi.stubEnv("GITHUB_ACTIONS", actions);
  vi.stubEnv("GITHUB_SHA", head);
  const config = await resolveConfig({}, "build");
  expect(config.define["import.meta.env.OBD2_BUILD_REVISION"]).toBe(JSON.stringify(revision));
});

it("refuses to build in GitHub Actions with a SHA from a different checkout", async () => {
  vi.stubEnv("GITHUB_ACTIONS", "true");
  vi.stubEnv("GITHUB_SHA", head.replace(/^./, (first) => first === "0" ? "1" : "0"));
  await expect(resolveConfig({}, "build")).rejects.toThrow("GITHUB_SHA não corresponde");
});
