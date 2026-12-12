import { execFile } from "node:child_process";
import { resolve } from "node:path";
import { performance } from "node:perf_hooks";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";

const exec = promisify(execFile);
const helperSource = fileURLToPath(new URL("./browse-process-footprint.c", import.meta.url));
const chromiumRoles = new Map([
  ["browser", "chromium_browser"],
  ["renderer", "chromium_renderer"],
  ["gpu", "chromium_gpu"],
  ["utility", "chromium_utility"],
]);
const webkitRoles = new Set([
  "webkit_host",
  "webkit_content",
  "webkit_network",
  "webkit_gpu",
  "webkit_helper",
]);

function isPid(value) {
  return Number.isSafeInteger(value) && value > 0;
}

export async function prepareBrowseFootprint(workDir) {
  if (process.platform !== "darwin") return { status: "macos_only" };
  const executable = resolve(workDir, "browse-process-footprint");
  try {
    await exec("/usr/bin/cc", ["-std=c11", "-O2", helperSource, "-o", executable], {
      timeout: 15_000,
    });
    return { status: "available", executable };
  } catch {
    return { status: "compiler_unavailable" };
  }
}

async function psSnapshot() {
  let stdout;
  try {
    ({ stdout } = await exec("/bin/ps", ["-axo", "pid=,ppid=,rss="], { timeout: 2_000 }));
  } catch {
    throw new Error("Cannot sample Browse RSS using ps (check local process-listing permissions)");
  }
  const processes = new Map();
  const children = new Map();
  for (const line of stdout.trim().split("\n")) {
    const [pid, parentPid, rssKiB] = line.trim().split(/\s+/).map(Number);
    if (!isPid(pid) || !Number.isSafeInteger(parentPid) || !Number.isSafeInteger(rssKiB)) continue;
    processes.set(pid, { parent_pid: parentPid, rss_kib: rssKiB });
    if (!children.has(parentPid)) children.set(parentPid, []);
    children.get(parentPid).push(pid);
  }
  return { processes, children };
}

async function discover(provider) {
  if (!provider) return { status: "not_configured", entries: [] };
  try {
    const entries = await provider();
    if (Array.isArray(entries)) return { status: "reported", entries };
  } catch {
    // Keep the numeric process-tree RSS when engine role discovery fails.
  }
  return { status: "unavailable", entries: [] };
}

async function collectFootprints(footprint, processes) {
  if (!footprint?.executable) return footprint?.status ?? "not_configured";
  const pids = processes.filter((p) => p.rss_kib !== null).map((p) => String(p.pid));
  if (pids.length === 0) return "unobserved";
  let stdout;
  try {
    ({ stdout } = await exec(footprint.executable, pids, { timeout: 2_000 }));
  } catch {
    return "unavailable";
  }
  const sizes = new Map(
    stdout
      .trim()
      .split("\n")
      .filter(Boolean)
      .map((line) => {
        return line.split(" ").map(Number);
      }),
  );
  for (const entry of processes) {
    const size = sizes.get(entry.pid);
    if (Number.isSafeInteger(size) && size >= 0) entry.physical_footprint_bytes = size;
  }
  if (sizes.size === 0) return "unobserved";
  return sizes.size === pids.length ? "observed" : "partial";
}

function rssTotal(processes) {
  const observed = processes.filter((p) => p.rss_kib !== null);
  return {
    rss_kib: observed.length ? observed.reduce((sum, p) => sum + p.rss_kib, 0) : null,
    observed_processes: observed.length,
    expected_processes: processes.length,
  };
}

function scopeStats(processes, scope) {
  return rssTotal(processes.filter((p) => p.scope === scope));
}

async function snapshot(config, withFootprint) {
  const [chromium, webkit] = await Promise.all([
    discover(config.chromiumProcesses),
    discover(config.webkitProcesses),
  ]);
  const os = await psSnapshot();
  const processes = new Map();
  function add(pid, role, scope, attribution) {
    if (!isPid(pid) || processes.has(pid)) return;
    const observed = os.processes.get(pid);
    processes.set(pid, {
      pid,
      role,
      scope,
      attribution,
      parent_pid: observed?.parent_pid ?? null,
      rss_kib: observed?.rss_kib ?? null,
      physical_footprint_bytes: null,
    });
  }

  add(config.nativePid, "native_worker", "native_worker", "supplied_pid");
  add(config.nodePid, "node_harness", "node_harness", "supplied_pid");
  if (config.chromiumPid) {
    add(config.chromiumPid, "chromium_browser", "chromium_tree", "supplied_pid");
    const types = new Map(chromium.entries.map(({ id, type }) => [id, chromiumRoles.get(type)]));
    const descendants = new Set(os.children.get(config.chromiumPid));
    for (const pid of descendants) {
      const role = types.get(pid);
      add(
        pid,
        role ?? "chromium_helper",
        "chromium_tree",
        role ? "cdp_and_descendant" : "descendant",
      );
      for (const child of os.children.get(pid) ?? []) descendants.add(child);
    }
  }
  for (const { pid, role, confidence } of webkit.entries) {
    add(
      pid,
      webkitRoles.has(role) ? role : "webkit_helper",
      "webkit_identified",
      confidence ?? "supplied_pid",
    );
  }
  const entries = [...processes.values()];
  const scopes = ["node_harness"];
  if (config.nativePid) scopes.push("native_worker");
  if (config.chromiumPid) scopes.push("chromium_tree");
  if (config.webkitProcesses) scopes.push("webkit_identified");
  const roles = new Map();
  for (const entry of entries) {
    if (!roles.has(entry.role)) roles.set(entry.role, []);
    roles.get(entry.role).push(entry);
  }
  return {
    discovery: { chromium: chromium.status, webkit: webkit.status },
    physical_footprint_status: withFootprint
      ? await collectFootprints(config.footprint, entries)
      : "checkpoint_only",
    processes: entries,
    groups: Object.fromEntries(scopes.map((scope) => [scope, scopeStats(entries, scope)])),
    roles: Object.fromEntries([...roles].map(([role, members]) => [role, rssTotal(members)])),
  };
}

function measurePeaks(samples) {
  const peaks = { groups: {}, roles: {}, processes: {} };
  function record(category, key, metric, value, sample) {
    const record = (peaks[category][key] ??= {});
    if (value !== null && (!record[metric] || value > record[metric].value)) {
      record[metric] = { value, phase: sample.phase, elapsed_ms: sample.elapsed_ms };
    }
  }
  for (const sample of samples) {
    for (const category of ["groups", "roles"]) {
      for (const [key, { rss_kib: rssKiB }] of Object.entries(sample[category])) {
        record(category, key, "rss_kib", rssKiB, sample);
      }
    }
    for (const entry of sample.processes) {
      const key = String(entry.pid);
      record("processes", key, "rss_kib", entry.rss_kib, sample);
      record("processes", key, "physical_footprint_bytes", entry.physical_footprint_bytes, sample);
    }
  }
  return peaks;
}

export function createBrowseRssObserver({
  intervalMs = 500,
  nodePid = process.pid,
  ...options
} = {}) {
  const config = { nodePid, ...options };
  const samples = [];
  const checkpoints = Object.create(null);
  let started;
  let pending;
  let timer;
  let phase = "baseline";
  let skipped = 0;
  let failed = 0;

  function capture(checkpoint) {
    const elapsed_ms = Math.round(performance.now() - started);
    const pointPhase = phase;
    pending = snapshot(config, checkpoint !== undefined)
      .then((values) => {
        const point = { elapsed_ms, phase: pointPhase, checkpoint: checkpoint ?? null, ...values };
        samples.push(point);
        if (checkpoint !== undefined) checkpoints[checkpoint] = point;
      })
      .finally(() => {
        pending = undefined;
      });
    return pending;
  }

  async function checkpoint(label) {
    if (pending) await pending.catch(() => {});
    phase = label;
    await capture(label);
  }

  return {
    async start() {
      started = performance.now();
      await checkpoint("baseline");
      timer = setInterval(() => {
        if (pending) {
          skipped++;
          return;
        }
        capture().catch(() => failed++);
      }, intervalMs);
      timer.unref();
    },
    setPhase(label) {
      phase = label;
    },
    checkpoint,
    sample: checkpoint,
    pointInTime() {
      return snapshot(config, true);
    },
    async stop() {
      clearInterval(timer);
      await checkpoint("final");
      return {
        method: {
          rss: "ps sampled per-PID RSS in KiB. Sums can count shared pages more than once.",
          physical_footprint:
            "Optional macOS proc_pid_rusage ri_phys_footprint in bytes at checkpoints only. Null means unobserved.",
          chromium:
            "OS descendants of the launch PID, with roles matched to reported Chromium CDP PIDs.",
          webkit:
            "Only PID and role pairs reported by the host. Expected process counts cover supplied PIDs and do not imply a complete WebKit process tree.",
        },
        interval_ms: intervalMs,
        skipped_interval_samples: skipped,
        failed_interval_samples: failed,
        physical_footprint_setup: config.footprint?.status ?? "not_configured",
        checkpoints,
        samples,
        peaks: measurePeaks(samples),
      };
    },
  };
}
