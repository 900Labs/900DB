import { createHash } from "node:crypto";
import assert from "node:assert/strict";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";

import { buildEnvironment, needsGuard, packageApp, checkApp } from "../tauri.mjs";

const args = ["build", "--bundles", "app", "--no-sign"];

test("the documented npm command checks macOS packaging without intercepting dev or help", () => {
  const pkg = JSON.parse(readFileSync(new URL("../../package.json", import.meta.url)));
  assert.equal(pkg.scripts.tauri, "node scripts/tauri.mjs");
  for (const command of [args, ["-v", ...args], ["bundle"], [...args, "--", "--help"]]) {
    assert.equal(needsGuard("darwin", command), true);
  }
  for (const command of [["dev"], ["info"], ["build", "--help"], ["--version"]]) {
    assert.equal(needsGuard("darwin", command), false);
  }
  for (const platform of ["linux", "win32"]) assert.equal(needsGuard(platform, args), false);
});

test("Rust receives remaps as individual arguments even with spaces and custom Cargo paths", () => {
  const root = join(tmpdir(), "sample source");
  const home = join(tmpdir(), "test account");
  const encoded = {
    CARGO_HOME: "custom cache",
    CARGO_TARGET_DIR: "output dir",
    RUSTFLAGS: "unused",
    CARGO_ENCODED_RUSTFLAGS: "--cfg\x1fexample",
  };
  for (const input of [{ RUSTFLAGS: "--cfg  example" }, encoded]) {
    const env = buildEnvironment(input, root, home);
    const cargo = input === encoded ? join(root, "custom cache") : join(home, ".cargo");
    assert.equal(env.CARGO_HOME, cargo);
    assert.equal(env.CARGO_TARGET_DIR, join(root, input.CARGO_TARGET_DIR || "target"));
    assert.equal(env.RUSTFLAGS, undefined);
    const flags = env.CARGO_ENCODED_RUSTFLAGS.split("\x1f");
    assert.deepEqual(flags.slice(0, 2), ["--cfg", "example"]);
    assert.ok(flags.includes("--remap-path-prefix=" + root + "=source"));
    assert.ok(
      flags.includes("--remap-path-prefix=" + join(cargo, "registry", "src") + "=cargo-registry"),
    );
  }
  assert.throws(() => buildEnvironment({}, root + "\x1f", home));
});

function fixture(t) {
  const target = mkdtempSync(join(tmpdir(), "app-check-"));
  t.after(() => rmSync(target, { recursive: true, force: true }));
  const app = join(target, "release", "bundle", "macos", "900DB.app");
  const bin = join(app, "Contents", "MacOS");
  mkdirSync(bin, { recursive: true });
  return {
    env: { CARGO_TARGET_DIR: target },
    app,
    create: () => writeFileSync(join(bin, "db900db-desktop"), "fixture"),
  };
}

test("missing and stale bundles cannot produce a pass, and a failed build stays failed", async (t) => {
  const { env, create } = fixture(t);
  const noOutput = (program) => {
    assert.equal(program, process.execPath);
    return { status: 0 };
  };
  t.mock.method(console, "error", () => {});
  assert.equal(await packageApp(args, env, noOutput), 2);
  create();
  assert.equal(await packageApp(args, env, noOutput), 2);
  assert.equal(await packageApp(args, env, () => ({ status: 6 })), 6);
  assert.equal(await packageApp(["build", "--no-bundle"], env, noOutput), 0);
});

const report =
  "app privacy: ok (3 files, executable sha256=" +
  createHash("sha256").update("fixture").digest("hex") +
  ")\n";

for (const status of [0, 1, 2]) {
  test("the actual app goes to the scanner and its status propagates " + status, async (t) => {
    const { env, app, create } = fixture(t);
    t.mock.method(console, "error", () => {});
    let calls = 0;
    const run = (program, argv, options) => {
      assert.equal(options.env, env);
      if (calls++ === 0) {
        assert.equal(program, process.execPath);
        assert.deepEqual(argv.slice(1), args);
        create();
        return { status: 0 };
      }
      assert.equal(program, "python3");
      if (calls === 3) {
        assert.deepEqual(argv, ["-B", "scripts/check_release_version.py", "--app", app]);
        return { status: 0, stdout: "release version: ok (source and app)" };
      }
      assert.deepEqual(argv, ["-B", "scripts/check_app_privacy.py", app]);
      return { status, stdout: report };
    };
    assert.equal(await packageApp(args, env, run), status);
    assert.equal(calls, status === 0 ? 3 : 2);
  });
}

test("a package needs a successful version check on the built app", async (t) => {
  t.mock.method(console, "error", () => {});
  for (const result of [
    { status: 1 },
    { status: null },
    { status: 0, stdout: "" },
    { status: 0, stdout: "release version: ok (source)" },
  ]) {
    const { env, create } = fixture(t);
    const run = (program, argv) => {
      if (program === process.execPath) {
        create();
        return { status: 0 };
      }
      return argv.includes("--app") ? result : { status: 0, stdout: report };
    };
    assert.equal(await packageApp(args, env, run), result.status === 1 ? 1 : 2);
  }
});

test("success requires a complete report for the same executable", async (t) => {
  const { env, app, create } = fixture(t);
  create();
  for (const result of [
    { status: null },
    { status: 0, stdout: "" },
    { status: 0, stdout: "app privacy: ok" },
    { status: 0, stdout: report, stderr: "unexpected" },
    { status: 0, stdout: report.replace(/[0-9a-f]{64}/, "0".repeat(64)) },
  ])
    assert.equal(await checkApp(app, env, () => result), 2);
});
