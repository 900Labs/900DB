import { execFile } from "node:child_process";
import { performance } from "node:perf_hooks";
import { promisify } from "node:util";

const exec = promisify(execFile);
const intervalMs = 500;

// ps reports resident pages in KiB on both macOS and Linux. Read the process
// tree in one snapshot so renderer restarts and new Chromium children count.
async function residentMemory(nativePid, browserPid) {
  const { stdout } = await exec("ps", ["-axo", "pid=,ppid=,rss="]);
  const processes = new Map();
  const children = new Map();
  for (const line of stdout.trim().split("\n")) {
    const [pid, parent, rss] = line.trim().split(/\s+/).map(Number);
    processes.set(pid, rss);
    if (!children.has(parent)) children.set(parent, []);
    children.get(parent).push(pid);
  }
  if (!processes.has(nativePid) || !processes.has(browserPid)) {
    throw new Error("Missing native worker or Chromium process in the RSS snapshot");
  }
  let browserKiB = 0;
  const browserTree = [browserPid];
  for (const pid of browserTree) {
    browserKiB += processes.get(pid);
    browserTree.push(...(children.get(pid) ?? []));
  }
  return {
    native_mib: processes.get(nativePid) / 1024,
    chromium_tree_mib: browserKiB / 1024,
    chromium_processes: browserTree.length,
  };
}

export function createMemorySampler(nativePid, browserPid) {
  const samples = [];
  const checkpoints = {};
  let started;
  let timer;
  let pending;
  let backgroundError;

  function capture() {
    if (!pending) {
      pending = residentMemory(nativePid, browserPid)
        .then((values) => {
          const point = { elapsed_ms: Math.round(performance.now() - started), ...values };
          samples.push(point);
          return point;
        })
        .finally(() => {
          pending = undefined;
        });
    }
    return pending;
  }

  return {
    async start() {
      if (!["darwin", "linux"].includes(process.platform)) {
        throw new Error("The Browse benchmark RSS sampler requires macOS or Linux ps");
      }
      started = performance.now();
      checkpoints.baseline = await capture();
      timer = setInterval(() => {
        capture().catch((error) => {
          backgroundError = error;
          clearInterval(timer);
        });
      }, intervalMs);
      timer.unref();
    },
    async sample(label) {
      checkpoints[label] = await capture();
    },
    async stop() {
      clearInterval(timer);
      if (backgroundError) throw backgroundError;
      checkpoints.final = await capture();
      const peak = (key) => samples.reduce((max, point) => Math.max(max, point[key]), 0);
      return {
        method:
          "ps sampled RSS in MiB; Chromium tree sums RSS and can count shared pages multiple times",
        interval_ms: intervalMs,
        peak_native_mib: peak("native_mib"),
        peak_chromium_tree_mib: peak("chromium_tree_mib"),
        checkpoints,
        samples,
      };
    },
  };
}
