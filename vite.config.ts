import { execFileSync } from "node:child_process";
import { configDefaults, defineConfig } from "vitest/config";

// https://v2.tauri.app/start/frontend/vite/
const host = process.env.TAURI_DEV_HOST;

function buildRevision(): string {
  if (process.env.GITHUB_ACTIONS !== "true") return "";
  const expected = process.env.GITHUB_SHA;
  const head = execFileSync("git", ["rev-parse", "HEAD"], { encoding: "utf8" }).trim();
  if (!expected || !/^[0-9a-f]{40}$/.test(expected) || expected !== head) {
    throw new Error("GITHUB_SHA não corresponde à revisão usada para compilar o OBD2 Scanner.");
  }
  // O mesmo prefixo aparece na etiqueta e nas notas da versão de teste.
  return head.slice(0, 12);
}

export default defineConfig(({ command }) => ({
  clearScreen: false,
  define: {
    "import.meta.env.OBD2_BUILD_REVISION": JSON.stringify(command === "build" ? buildRevision() : ""),
  },
  server: {
    port: 1420,
    strictPort: true,
    host: host || false,
    hmr: host ? { protocol: "ws", host, port: 1421 } : undefined,
    watch: { ignored: ["**/src-tauri/**"] },
  },
  envPrefix: ["VITE_", "TAURI_ENV_*"],
  build: {
    target: "es2022",
    minify: true, // Vite 8 default (Oxc minifier)
    sourcemap: false,
  },
  test: {
    exclude: [...configDefaults.exclude, "target/**"],
  },
}));
