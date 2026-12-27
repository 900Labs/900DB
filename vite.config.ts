import { readFileSync, statSync } from "node:fs";
import { defineConfig } from "vitest/config";
import { svelte } from "@sveltejs/vite-plugin-svelte";

import { encodeHelpIndex } from "./src/lib/help-topics";

const TAURI_DEV_PORT = 1420;

function bundledHelp(): string {
  const isFile = (name: string) => statSync(name, { throwIfNoEntry: false })?.isFile();
  if (!isFile("public/help/index.html")) return "";
  const index = "public/help/search/search_index.json";
  return encodeHelpIndex(isFile(index) ? readFileSync(index, "utf8") : "");
}

export default defineConfig({
  plugins: [
    {
      name: "bundled-help-titles",
      apply: "build",
      transformIndexHtml() {
        // Leave the full offline search index in the help window's assets.
        return [{ tag: "meta", attrs: { name: "900db-help", content: bundledHelp() } }];
      },
    },
    svelte({
      dynamicCompileOptions({ compileOptions, environment }) {
        // Vitest's default pool compiles components with `generate: 'server'`
        // because the test environment's consumer is 'server'. That makes
        // Svelte 5 `mount()` throw `lifecycle_function_unavailable`. For the
        // renderer's DOM-level component tests we need the client build, so
        // force client generation whenever vitest is running, regardless of
        // the environment consumer.
        if (process.env.VITEST === "true") {
          void environment;
          return { ...compileOptions, generate: "client" };
        }
        return undefined;
      },
    }),
  ],
  clearScreen: false,
  server: {
    port: TAURI_DEV_PORT,
    strictPort: true,
    host: "localhost",
  },
  envPrefix: ["VITE_", "TAURI_ENV_*"],
  build: {
    target: "es2021",
    outDir: "dist",
    emptyOutDir: true,
  },
  resolve: {
    // Under vitest (node pool, server consumer) Svelte's package exports
    // resolve to the server entry, which makes `mount()` throw. Promote the
    // `browser` export condition so `svelte` and its subpaths resolve to the
    // client build for DOM-level component tests. This only affects the test
    // process; production builds already use the client conditions.
    conditions: process.env.VITEST === "true" ? ["browser", "module", "import"] : undefined,
  },
  test: {
    environment: "node",
    include: ["src/**/*.test.ts"],
    server: {
      deps: {
        inline: [/svelte/],
      },
    },
  },
});