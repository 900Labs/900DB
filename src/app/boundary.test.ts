import { describe, it, expect } from "vitest";
import { readdirSync, readFileSync, statSync } from "node:fs";
import { join, relative } from "node:path";
import { RENDERER_BOUNDARY_VERSION } from "./boundary";

const SRC_ROOT = join(__dirname, "..");

// The renderer is untrusted presentation. It must never import native modules,
// database drivers, or reach into native core/adapter crates. A real import of
// any of these in renderer source fails this test.
const FORBIDDEN_MODULES = [
  "node:fs",
  "node:child_process",
  "node:net",
  "node:tls",
  "node:os",
  "node:cluster",
  " \"fs\"",
  " 'fs'",
  " \"child_process\"",
  " \"net\"",
  " \"tls\"",
  " \"os\"",
];

const FORBIDDEN_NATIVE_PATHS = ["../src-tauri", "../crates", "src-tauri/", "crates/"];

function listRendererSource(dir: string, acc: string[] = []): string[] {
  for (const entry of readdirSync(dir)) {
    if (entry === "node_modules" || entry === "dist") {
      continue;
    }
    const full = join(dir, entry);
    if (statSync(full).isDirectory()) {
      listRendererSource(full, acc);
    } else if (/\.(ts|svelte|js)$/.test(entry) && !/\.(test|spec)\.(ts|js)$/.test(entry)) {
      acc.push(full);
    }
  }
  return acc;
}

describe("renderer boundary", () => {
  it("exports a stable renderer boundary version", () => {
    expect(RENDERER_BOUNDARY_VERSION).toBe(1);
  });

  it("renders at least one Svelte entry component", () => {
    const files = listRendererSource(SRC_ROOT);
    expect(files.map((f) => relative(SRC_ROOT, f))).toContain("App.svelte");
  });

  it("renderer source imports no native modules or native core/adapter paths", () => {
    const files = listRendererSource(SRC_ROOT);
    expect(files.length).toBeGreaterThan(0);
    const violations: string[] = [];
    for (const file of files) {
      const text = readFileSync(file, "utf8");
      const rel = relative(SRC_ROOT, file);
      for (const forbidden of FORBIDDEN_MODULES) {
        if (text.includes(forbidden)) {
          violations.push(`${rel}: forbidden module import -> ${forbidden.trim()}`);
        }
      }
      for (const forbidden of FORBIDDEN_NATIVE_PATHS) {
        if (text.includes(forbidden)) {
          violations.push(`${rel}: reaches native path -> ${forbidden}`);
        }
      }
    }
    expect(violations, violations.join("\n")).toEqual([]);
  });
});
