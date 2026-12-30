// Keep development and non-macOS commands on the normal Tauri CLI. For a
// macOS package, check the app that this invocation actually wrote.
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { createReadStream, lstatSync, statSync } from "node:fs";
import { homedir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const separator = "\x1f";

export function buildEnvironment(env, root, home) {
  const cargo = resolve(root, env.CARGO_HOME || join(home, ".cargo"));
  const target = resolve(root, env.CARGO_TARGET_DIR || "target");
  const flags =
    env.CARGO_ENCODED_RUSTFLAGS !== undefined
      ? env.CARGO_ENCODED_RUSTFLAGS.split(separator)
      : (env.RUSTFLAGS || "").split(" ");
  // Cargo uses the encoded form first. It keeps paths with spaces intact.
  for (const [prefix, label] of [
    [root, "source"],
    [target, "build"],
    [join(cargo, "registry", "src"), "cargo-registry"],
    [join(cargo, "git", "checkouts"), "cargo-checkouts"],
  ]) {
    if (prefix.includes(separator)) throw new Error();
    flags.push("--remap-path-prefix=" + prefix + "=" + label);
  }
  const result = {
    ...env,
    CARGO_HOME: cargo,
    CARGO_TARGET_DIR: target,
    CARGO_ENCODED_RUSTFLAGS: flags.filter(Boolean).join(separator),
  };
  delete result.RUSTFLAGS;
  return result;
}

function stamp(app) {
  const file = statSync(join(app, "Contents/MacOS/db900db-desktop"), {
    bigint: true,
    throwIfNoEntry: false,
  });
  return file && [file.dev, file.ino, file.ctimeNs].join(":");
}

function optionsOnly(args) {
  const end = args.indexOf("--");
  return end < 0 ? args : args.slice(0, end);
}

export function needsGuard(platform, args) {
  const options = optionsOnly(args);
  const command = options.find((arg) => !arg.startsWith("-"));
  return (
    platform === "darwin" &&
    ["build", "bundle"].includes(command) &&
    !options.some((arg) => ["--help", "-h", "--version", "-V"].includes(arg))
  );
}

export async function packageApp(args, env, run = spawnSync) {
  const options = optionsOnly(args);
  const profile = options.includes("--debug") || options.includes("-d") ? "debug" : "release";
  const app = join(env.CARGO_TARGET_DIR, profile, "bundle/macos/900DB.app");
  const before = stamp(app);
  const built =
    run(
      process.execPath,
      [fileURLToPath(import.meta.resolve("@tauri-apps/cli/tauri.js")), ...args],
      { stdio: "inherit", env },
    ).status ?? 2;
  if (built !== 0 || options.includes("--no-bundle")) return built;
  const after = stamp(app);
  if (!after || after === before) {
    console.error("App privacy check incomplete. Expected a newly built local macOS app.");
    return 2;
  }
  const privacy = await checkApp(app, env, run);
  if (privacy !== 0) return privacy;
  const version = run("python3", ["-B", "scripts/check_release_version.py", "--app", app], {
    env,
    encoding: "utf8",
    maxBuffer: 1024,
  });
  if (version.status === 1) {
    console.error("App version mismatch. Check the release manifests and bundled Info.plist.");
    return 1;
  }
  if (
    version.status !== 0 ||
    version.stderr ||
    version.stdout?.trimEnd() !== "release version: ok (source and app)"
  ) {
    console.error("App version check incomplete. Check Cargo and the release scripts.");
    return 2;
  }
  console.log(version.stdout.trimEnd());
  return 0;
}

// A truncated checker can exit successfully without inspecting anything.
// Bind its positive report to the executable on disk before accepting it.
export async function checkApp(app, env, run = spawnSync) {
  const checker = "scripts/check_app_privacy.py";
  const script = lstatSync(checker, { throwIfNoEntry: false });
  if (!script?.isFile() || !script.size) {
    console.error("App privacy checker missing or empty. Restore the build scripts.");
    return 2;
  }
  const result = run("python3", ["-B", checker, app], { env, encoding: "utf8", maxBuffer: 1024 });
  if (result.status === 1) {
    console.error("App privacy check failed. Keep the bundle local.");
    return 1;
  }
  if (
    result.status !== 0 ||
    result.stderr ||
    !/^app privacy: ok \(3 files, executable sha256=[0-9a-f]{64}\)$/.test(result.stdout?.trimEnd())
  )
    return 2;
  const digest = createHash("sha256");
  for await (const chunk of createReadStream(join(app, "Contents/MacOS/db900db-desktop"))) {
    digest.update(chunk);
  }
  const expected = "app privacy: ok (3 files, executable sha256=" + digest.digest("hex") + ")";
  if (result.stdout.trimEnd() !== expected) return 2;
  console.log(expected);
  return 0;
}

if (import.meta.main === undefined) throw new Error("Use the Node.js version in local setup.");

if (import.meta.main) {
  const args = process.argv.slice(2);
  const checkOnly = args[0] === "check-app";
  if (!checkOnly && !needsGuard(process.platform, args)) {
    await import("@tauri-apps/cli/tauri.js");
  } else {
    try {
      process.exitCode = checkOnly
        ? await checkApp(process.env.APP, process.env)
        : await packageApp(args, buildEnvironment(process.env, process.cwd(), homedir()));
    } catch {
      process.exitCode = 2;
    }
    if (process.exitCode !== 0)
      console.error("Build or privacy check failed. Keep all output private.");
  }
}
