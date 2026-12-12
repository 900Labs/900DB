import assert from "node:assert/strict";
import { rm } from "node:fs/promises";
import { release } from "node:os";
import { setTimeout as delay } from "node:timers/promises";
import { pathToFileURL } from "node:url";
import { parseArgs } from "node:util";
import { chromium } from "playwright-core";
import {
  boundedInteger,
  createVerifier,
  deadlineMs,
  lastPage,
  pageSize,
  prepareBrowseFixture,
  runBrowseTraversal,
  snapshotChromiumPage,
  startNative,
  viewport,
  warmupCycles,
} from "./benchmark-browse.mjs";
import { createBrowseRssObserver, prepareBrowseFootprint } from "./browse-rss-observer.mjs";

const origin = "https://renderer.invalid";
export const payloadControlDocument =
  "<!doctype html><html><head><title>Browse payload control</title></head><body></body></html>";

// Only the session ID and request counter survive a step. Each reply is
// decoded and consumed here, while the shared Node verifier checks every ID.
export function installPayloadControl({ table, transport, pageSize, lastPage, deadlineMs }) {
  let sessionId;
  let requestId = 0;

  async function invoke(cmd, args) {
    const reply = await window.invokeBenchmarkNative(cmd, args);
    return transport === "text" ? JSON.parse(reply) : reply;
  }

  async function runStep({ action, pageIndex, settle }) {
    const started = performance.now();
    let discoverStarted;
    if (action === "connect") {
      const { session } = await invoke("connect_sqlite", {});
      sessionId = session.session_id;
      discoverStarted = performance.now();
      const { objects } = await invoke("discover", { sessionId });
      if (objects[0]?.name !== table) throw new Error("Control did not receive the fixture table");
    } else if (action === "disconnect") {
      await invoke("close_session", { sessionId });
      sessionId = undefined;
    } else {
      if (action === "open") await invoke("describe_object", { sessionId, name: table });
      const { page, rows, truncated } = await invoke("browse_page", {
        sessionId,
        requestId: ++requestId,
        request: {
          object_name: table,
          filter_column: null,
          filter_value: null,
          sort_column: null,
          sort_direction: null,
          page: pageIndex,
        },
      });
      if (
        page !== pageIndex ||
        rows.length !== pageSize ||
        rows[0][0].value.digits !== String(pageIndex * pageSize + 1) ||
        rows.at(-1)[0].value.digits !== String((pageIndex + 1) * pageSize) ||
        truncated !== pageIndex < lastPage
      ) {
        throw new Error(`Unexpected payload for page index ${pageIndex}`);
      }
    }
    const received = performance.now();
    const timings = { payload_received_ms: received - started };
    if (settle) {
      await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)));
      const settled = performance.now();
      timings.settled_ms = settled - started;
      if (discoverStarted !== undefined) {
        timings.discover_to_payload_received_ms = received - discoverStarted;
        timings.discover_to_settled_ms = settled - discoverStarted;
      }
    }
    return { timings, gridNodes: 0 };
  }

  window.runBenchmarkStep = async (args) => {
    let timer;
    try {
      return await Promise.race([
        runStep(args),
        new Promise((_, reject) => {
          timer = setTimeout(() => reject(new Error("Payload control step timed out")), deadlineMs);
        }),
      ]);
    } finally {
      clearTimeout(timer);
    }
  };
}

async function installBrowser(browser, verifier, fixture, transport) {
  const page = await browser.newPage({ viewport });
  await page.route("**/*", (route) => {
    if (route.request().url() === `${origin}/`) {
      return route.fulfill({
        contentType: "text/html; charset=utf-8",
        body: payloadControlDocument,
      });
    }
    return route.fulfill({ status: 404, body: "" });
  });
  const errors = [];
  page.on("pageerror", (error) => errors.push(error));
  const invoke =
    transport === "text"
      ? async (_, cmd, args) => JSON.stringify(await verifier.invoke(cmd, args))
      : (_, cmd, args) => verifier.invoke(cmd, args);
  await page.exposeBinding("invokeBenchmarkNative", invoke);
  await page.addInitScript(installPayloadControl, {
    table: fixture.table,
    transport,
    pageSize,
    lastPage,
    deadlineMs,
  });
  await page.goto(origin);
  return { page, errors };
}

async function diagnose(page, observer) {
  const idleMs = 5_000;
  const settleMs = 1_000;
  const session = await page.context().newCDPSession(page);
  async function snapshot() {
    const [pageMetrics, memory] = await Promise.all([
      snapshotChromiumPage(session),
      observer.pointInTime(),
    ]);
    return { ...pageMetrics, memory };
  }
  try {
    // The primary sampler has stopped. These snapshots are for the GC diagnostic only.
    const primaryIdleEnd = await snapshotChromiumPage(session);
    await delay(idleMs);
    const before = await snapshot();
    await session.send("HeapProfiler.collectGarbage");
    await delay(settleMs);
    return {
      primary_idle_end: primaryIdleEnd,
      post_workload_forced_gc: {
        minimum_wait_after_primary_ms: idleMs,
        settle_after_gc_ms: settleMs,
        before,
        after: await snapshot(),
      },
    };
  } finally {
    await session.detach();
  }
}

async function main() {
  const { values } = parseArgs({
    options: {
      transport: { type: "string", default: "object" },
      samples: { type: "string", default: "40" },
      "deep-page": { type: "string", default: String(lastPage) },
      "idle-ms": { type: "string", default: "10000" },
      "chromium-diagnostics": { type: "boolean" },
      help: { type: "boolean", short: "h" },
    },
  });
  if (values.help) {
    console.log(
      "Usage: node scripts/browse-payload-control.mjs [--transport object|text] [--samples 40] " +
        "[--deep-page 999] [--idle-ms 10000] [--chromium-diagnostics]",
    );
    return;
  }
  const { transport } = values;
  assert(["object", "text"].includes(transport), "--transport must be object or text");
  const samples = boundedInteger(values.samples, "--samples", 1, 1000);
  const deepPage = boundedInteger(values["deep-page"], "--deep-page", 2, lastPage);
  const idleMs = boundedInteger(values["idle-ms"], "--idle-ms", 500, 60_000);
  const { build, directory, database, fixture } = await prepareBrowseFixture({
    includeRenderer: false,
  });
  let browser;
  let worker;
  try {
    const footprint = await prepareBrowseFootprint(directory);
    browser = await chromium.launch();
    worker = await startNative(database);
    const verifier = createVerifier(worker, fixture);
    const { page, errors } = await installBrowser(browser, verifier, fixture, transport);
    const cdp = await browser.newBrowserCDPSession();
    const chromiumProcesses = async () => (await cdp.send("SystemInfo.getProcessInfo")).processInfo;
    const chromiumPid = (await chromiumProcesses()).find(
      (process) => process.type === "browser",
    )?.id;
    assert(Number.isInteger(chromiumPid), "Chromium did not report its browser PID");
    const observer = createBrowseRssObserver({
      nativePid: worker.pid,
      chromiumPid,
      chromiumProcesses,
      footprint,
    });
    let diagnostics;
    const results = await runBrowseTraversal(
      verifier,
      (args) => page.evaluate((input) => window.runBenchmarkStep(input), args),
      () => assert.equal(errors.length, 0, errors[0]?.message),
      {
        start: observer.start,
        setPhase: observer.setPhase,
        sample: observer.checkpoint,
        stop: observer.stop,
      },
      {
        samples,
        deepPage,
        idleMs,
        async afterQuietPeriod() {
          if (values["chromium-diagnostics"]) diagnostics = await diagnose(page, observer);
        },
      },
    );
    await cdp.detach();

    const { native_command_counts: counts } = results.checks;
    console.log(
      JSON.stringify(
        {
          report_version: 1,
          created_at_utc: new Date().toISOString(),
          scope:
            "Local development-only control using a constant HTML document and real SQLite responses",
          environment: {
            os: process.platform,
            os_release: release(),
            arch: process.arch,
            node: process.version,
            chromium: browser.version(),
            viewport,
          },
          build,
          fixture,
          workload: {
            transport,
            page_size: pageSize,
            deep_page_index: deepPage,
            samples_per_measured_class: samples,
            warmup_cycles: warmupCycles,
            idle_ms: idleMs,
            sessions: counts.connect_sqlite,
            pages: counts.browse_page,
            pacing:
              "One Playwright evaluation per step and two animation frames on settled steps, as in the visual benchmark. Steps issue the expected database commands directly and skip DOM work and UI-only command stubs. The same action sequence can complete faster without rendering.",
            retention:
              "Checks the first and last ID and truncated flag in Chromium and discards each page; the Node verifier checks every ID in each worker response.",
            binding:
              transport === "text"
                ? "JSON.stringify of the Node-decoded response value before Playwright serialization, with JSON.parse in Chromium"
                : "Playwright's object serialization and decoding of the Node-decoded response value",
          },
          ...results,
          checks: { ...results.checks, checked_grid_nodes: "No grid is created in this control" },
          post_measurement_diagnostics: diagnostics,
        },
        null,
        2,
      ),
    );
  } finally {
    try {
      try {
        await worker?.stop();
      } finally {
        await browser?.close();
      }
    } finally {
      await rm(directory, { recursive: true, force: true });
    }
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  main().catch((error) => {
    console.error(error);
    process.exitCode = 1;
  });
}
