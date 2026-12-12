import assert from "node:assert/strict";
import { execFile, spawn } from "node:child_process";
import { randomUUID } from "node:crypto";
import { once } from "node:events";
import { readFile, rm } from "node:fs/promises";
import { createServer } from "node:http";
import { availableParallelism, cpus, release, totalmem } from "node:os";
import { join } from "node:path";
import { createInterface } from "node:readline";
import { setTimeout as delay } from "node:timers/promises";
import { fileURLToPath } from "node:url";
import { parseArgs, promisify } from "node:util";
import { chromium } from "playwright-core";
import {
  boundedInteger,
  createVerifier,
  deadlineMs,
  dist,
  installBrowser,
  installRendererBenchmark,
  lastPage,
  pageSize,
  prepareBrowseFixture,
  rendererBenchmarkConfig,
  runBrowseTraversal,
  snapshotChromiumPage,
  startNative,
  viewport,
  warmupCycles,
} from "./benchmark-browse.mjs";
import { installPayloadControl, payloadControlDocument } from "./browse-payload-control.mjs";
import { createBrowseRssObserver, prepareBrowseFootprint } from "./browse-rss-observer.mjs";

const arms = {
  "chromium-binding": "Headless Chromium, Playwright object binding and page.evaluate control",
  "chromium-text":
    "Headless Chromium, Playwright text binding with JSON.parse and page.evaluate control",
  "chromium-http": "Headless Chromium, loopback fetch JSON and loopback control",
  "webkit-http": "Visible macOS WKWebView, loopback fetch JSON and loopback control",
  "chromium-http-payload": "Headless Chromium, loopback fetch JSON on a constant HTML document",
  "webkit-http-payload": "Visible macOS WKWebView, loopback fetch JSON on a constant HTML document",
};
const runFile = promisify(execFile);

async function withDeadline(promise, message, timeoutMs = 2 * deadlineMs) {
  const timer = new AbortController();
  try {
    return await Promise.race([
      promise,
      delay(timeoutMs, undefined, { signal: timer.signal }).then(() => {
        throw new Error(message);
      }),
    ]);
  } finally {
    timer.abort();
  }
}

// Runs as the same external bootstrap script in both loopback renderers.
function bootstrapHttpRenderer(config, route, install, payloadOnly) {
  async function post(path, body) {
    const response = await fetch(route + path, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(body),
      credentials: "omit",
      redirect: "error",
    });
    if (!response.ok) throw new Error(`${path}: HTTP ${response.status}`);
    return response.json();
  }

  function reportError(error) {
    post("/failure", { message: error?.message ?? String(error) }).catch(() => {});
  }

  window.addEventListener("error", (event) => reportError(event.error ?? event.message));
  window.addEventListener("unhandledrejection", (event) => reportError(event.reason));
  window.invokeBenchmarkNative = (cmd, args) => post("/invoke", { cmd, args });
  install(config);

  async function control() {
    await new Promise((resolve) =>
      window.addEventListener("DOMContentLoaded", resolve, { once: true }),
    );
    const expires = performance.now() + config.deadlineMs;
    while (
      !payloadOnly &&
      document.querySelector("main.connect button")?.textContent.trim() !== "Open SQLite Database"
    ) {
      if (performance.now() > expires) throw new Error("Open SQLite Database did not render");
      await new Promise(requestAnimationFrame);
    }
    await post("/ready", {
      width: innerWidth,
      height: innerHeight,
      device_pixel_ratio: devicePixelRatio,
      visibility: document.visibilityState,
      user_agent: navigator.userAgent,
    });
    for (;;) {
      const { id, args } = await post("/next", {});
      const rendered = await window.runBenchmarkStep(args);
      await post("/result", { id, rendered });
    }
  }

  control().catch(reportError);
}

async function startLoopback(verifier, fixture, assetHashes) {
  const route = "/" + randomUUID();
  const payloadOnly = assetHashes === undefined;
  const allowedAssets = new Set(
    Object.keys(assetHashes ?? {}).filter((asset) => /^assets\/[\w.-]+\.(js|css)$/.test(asset)),
  );
  const index = payloadOnly
    ? payloadControlDocument
    : await readFile(join(dist, "index.html"), "utf8");
  assert(index.includes("</head>"), "Expected the renderer document to have a head");
  const html = index.replace("</head>", `<script src="${route}/bootstrap.js"></script></head>`);
  const config = rendererBenchmarkConfig(fixture);
  const install = payloadOnly ? installPayloadControl : installRendererBenchmark;
  if (payloadOnly) config.transport = "http";
  const script = `(${bootstrapHttpRenderer})(${JSON.stringify(config)}, ${JSON.stringify(route)}, ${install}, ${payloadOnly});`;
  const ready = Promise.withResolvers();
  let origin;
  let hostHeader;
  let failure;
  let active;
  let poll;
  let nextId = 0;

  function checkErrors() {
    if (failure) throw failure;
  }

  function fail(error) {
    failure ??= error;
    ready.resolve(null);
    active?.reject(failure);
  }

  function send(response, status, body, type = "application/json") {
    response.writeHead(status, { "Content-Type": type, "Cache-Control": "no-store" });
    response.end(body);
  }

  function deliver() {
    if (!active || active.delivered || !poll) return;
    const response = poll;
    poll = undefined;
    active.delivered = true;
    send(response, 200, JSON.stringify({ id: active.id, args: active.args }));
  }

  async function handle(request, response) {
    if (request.headers.host !== hostHeader) return send(response, 403, "");
    response.setHeader("X-Content-Type-Options", "nosniff");
    response.setHeader("Referrer-Policy", "same-origin");
    response.setHeader(
      "Content-Security-Policy",
      "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; font-src 'self'; connect-src 'self'; base-uri 'none'; frame-ancestors 'none'; form-action 'none'",
    );
    const path = request.url;
    if (request.method === "GET") {
      if (path === route + "/") return send(response, 200, html, "text/html; charset=utf-8");
      if (path === route + "/bootstrap.js") return send(response, 200, script, "text/javascript");
      if (path.startsWith("/") && allowedAssets.has(path.slice(1))) {
        const type = path.endsWith(".js") ? "text/javascript" : "text/css";
        return send(response, 200, await readFile(join(dist, path.slice(1))), type);
      }
      return send(response, 404, "");
    }
    if (
      request.method !== "POST" ||
      !path.startsWith(route + "/") ||
      request.headers.origin !== origin ||
      request.headers["content-type"] !== "application/json"
    ) {
      return send(response, 403, "");
    }
    if (Number(request.headers["content-length"]) > 8192) return send(response, 413, "");
    request.setEncoding("utf8");
    let data = "";
    for await (const chunk of request) {
      if (data.length + chunk.length > 8192) return send(response, 413, "");
      data += chunk;
    }
    const body = JSON.parse(data);
    switch (path.slice(route.length)) {
      case "/ready":
        assert.deepEqual(
          { width: body.width, height: body.height },
          viewport,
          "CSS viewport mismatch",
        );
        assert.equal(body.visibility, "visible");
        ready.resolve(body);
        break;
      case "/failure":
        fail(new Error(body.message));
        break;
      case "/next":
        assert(!poll, "Multiple pending step requests");
        poll = response;
        response.once("close", () => {
          if (poll === response) poll = undefined;
        });
        deliver();
        return;
      case "/result":
        assert(active?.delivered && active.id === body.id, "Unexpected renderer step result");
        active.resolve(body.rendered);
        active = undefined;
        break;
      case "/invoke":
        assert.equal(typeof body.cmd, "string", "Native command must be a string");
        return send(response, 200, JSON.stringify(await verifier.invoke(body.cmd, body.args)));
      default:
        return send(response, 404, "");
    }
    send(response, 200, "null");
  }

  const server = createServer((request, response) => {
    handle(request, response).catch((error) => {
      fail(error);
      if (!response.headersSent) send(response, 500, "");
      else response.destroy();
    });
  });
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  hostHeader = `127.0.0.1:${server.address().port}`;
  origin = `http://${hostHeader}`;
  return {
    url: origin + route + "/",
    async ready() {
      const details = await withDeadline(ready.promise, "Loopback renderer did not start");
      checkErrors();
      return details;
    },
    runStep(args) {
      checkErrors();
      assert(!active, "Renderer step already active");
      const deferred = Promise.withResolvers();
      active = { ...deferred, id: ++nextId, args };
      deliver();
      return withDeadline(
        deferred.promise,
        `Loopback renderer stalled at ${args.action} ${args.pageIndex}`,
      );
    },
    checkErrors,
    async close() {
      const closed = new Promise((resolve, reject) =>
        server.close((error) => (error ? reject(error) : resolve())),
      );
      server.closeAllConnections();
      await closed;
    },
  };
}

async function startWebKit(executable, url) {
  const child = spawn(executable, [url], { stdio: ["pipe", "pipe", "inherit"] });
  const closed = new Promise((resolve) => child.once("close", resolve));
  child.stdin.on("error", () => {});
  const lines = createInterface({ input: child.stdout, crlfDelay: Infinity });
  const reader = lines[Symbol.asyncIterator]();
  await once(child, "spawn");

  async function read(event) {
    const line = await withDeadline(reader.next(), `WKWebView host did not report ${event}`);
    assert(!line.done, `WKWebView host closed before reporting ${event}`);
    const message = JSON.parse(line.value);
    assert.equal(message.event, event, message.message);
    assert.equal(message.host_pid, child.pid);
    return message;
  }

  async function close() {
    child.stdin.end("quit\n");
    try {
      await withDeadline(closed, "WKWebView host did not exit", 2000);
    } catch {
      child.kill("SIGKILL");
      await closed;
    } finally {
      lines.close();
    }
  }

  try {
    const ready = await read("ready");
    return {
      build: ready.webkit_build,
      async processes() {
        child.stdin.write("pids\n");
        const pids = await read("pids");
        return [
          ["webkit_host", pids.host_pid],
          ["webkit_content", pids.web_content_pid],
          ["webkit_network", pids.network_pid],
          ["webkit_gpu", pids.gpu_pid],
        ]
          .filter(([, pid]) => Number.isInteger(pid) && pid > 0)
          .map(([role, pid]) => ({
            role,
            pid,
            confidence: role === "webkit_host" ? "spawned_host" : "owned_webview_or_data_store",
          }));
      },
      close,
    };
  } catch (error) {
    await close();
    throw error;
  }
}

async function main() {
  const { values } = parseArgs({
    options: {
      arm: { type: "string" },
      samples: { type: "string", default: "40" },
      "deep-page": { type: "string", default: String(lastPage) },
      "idle-ms": { type: "string", default: "10000" },
      "device-scale-factor": { type: "string" },
      "wk-host": { type: "string" },
      "chromium-diagnostics": { type: "boolean" },
      "collect-chromium-gc": { type: "boolean" },
      help: { type: "boolean", short: "h" },
    },
  });
  if (values.help) {
    console.log(
      `Usage: node scripts/compare-browse-rss.mjs --arm <${Object.keys(arms).join("|")}> [--wk-host <compiled OS host>] [--samples 40] [--deep-page 999] [--idle-ms 10000] [--device-scale-factor 1|2] [--chromium-diagnostics] [--collect-chromium-gc]`,
    );
    return;
  }
  const arm = values.arm;
  assert(Object.hasOwn(arms, arm), "Choose a comparison arm with --arm");
  const webkit = arm.startsWith("webkit-");
  const payloadOnly = arm.endsWith("-payload");
  const useLoopback = arm.includes("-http");
  assert(!webkit || process.platform === "darwin", "The WKWebView comparison requires macOS");
  const chromiumDiagnostics = values["chromium-diagnostics"] || values["collect-chromium-gc"];
  assert(!webkit || !chromiumDiagnostics, "Chromium diagnostics require a Chromium arm");
  const samples = boundedInteger(values.samples, "--samples", 1, 1000);
  const deepPage = boundedInteger(values["deep-page"], "--deep-page", 2, lastPage);
  const idleMs = boundedInteger(values["idle-ms"], "--idle-ms", 500, 60_000);
  const scale = values["device-scale-factor"];
  let deviceScaleFactor;
  if (scale !== undefined) {
    assert(useLoopback && !webkit, "--device-scale-factor requires a Chromium HTTP arm");
    assert(scale === "1" || scale === "2", "--device-scale-factor must be 1 or 2");
    deviceScaleFactor = Number(scale);
  }
  const { build, directory, database, fixture } = await prepareBrowseFixture({
    includeRenderer: !payloadOnly,
  });
  let browser;
  let host;
  let worker;
  let loopback;
  let report;
  let cleanup;
  try {
    let executable = values["wk-host"];
    if (webkit && !executable) {
      executable = join(directory, "browse-webview-host");
      const source = fileURLToPath(new URL("./browse-webview-host.swift", import.meta.url));
      await runFile("xcrun", ["swiftc", "-O", source, "-o", executable], { timeout: 60_000 });
    }
    const footprint = await prepareBrowseFootprint(directory);
    if (!webkit) browser = await chromium.launch();
    worker = await startNative(database);
    const verifier = createVerifier(worker, fixture);
    let page;
    let runStep;
    let checkErrors;
    let rendererEnvironment;
    if (useLoopback) {
      loopback = await startLoopback(verifier, fixture, build.renderer_asset_sha256);
      if (webkit) host = await startWebKit(executable, loopback.url);
      else {
        page = await browser.newPage({ viewport, deviceScaleFactor });
        page.setDefaultTimeout(deadlineMs);
        await page.goto(loopback.url);
      }
      rendererEnvironment = await loopback.ready();
      if (deviceScaleFactor !== undefined) {
        assert.equal(rendererEnvironment.device_pixel_ratio, deviceScaleFactor);
      }
      runStep = loopback.runStep;
      checkErrors = loopback.checkErrors;
    } else {
      const bindingMode = arm === "chromium-text" ? "text" : "object";
      const installed = await installBrowser(browser, verifier, fixture, { bindingMode });
      page = installed.page;
      runStep = (args) => page.evaluate((args) => window.runBenchmarkStep(args), args);
      checkErrors = () => assert.equal(installed.errors.length, 0, installed.errors[0]?.message);
      rendererEnvironment = await page.evaluate(() => ({
        width: innerWidth,
        height: innerHeight,
        device_pixel_ratio: devicePixelRatio,
        visibility: document.visibilityState,
        user_agent: navigator.userAgent,
      }));
      assert.deepEqual(
        { width: rendererEnvironment.width, height: rendererEnvironment.height },
        viewport,
      );
    }

    const observerOptions = { nativePid: worker.pid, intervalMs: 500, footprint };
    if (browser) {
      const cdp = await browser.newBrowserCDPSession();
      observerOptions.chromiumProcesses = async () =>
        (await cdp.send("SystemInfo.getProcessInfo")).processInfo;
      observerOptions.chromiumPid = (await observerOptions.chromiumProcesses()).find(
        (process) => process.type === "browser",
      )?.id;
      assert(
        Number.isInteger(observerOptions.chromiumPid),
        "Chromium did not report its browser PID",
      );
    } else {
      observerOptions.webkitProcesses = host.processes;
    }
    const observer = createBrowseRssObserver(observerOptions);
    const pageCdp = chromiumDiagnostics && (await page.context().newCDPSession(page));
    const diagnostics = {};
    const results = await runBrowseTraversal(verifier, runStep, checkErrors, observer, {
      samples,
      deepPage,
      idleMs,
      beforeBrowse: pageCdp
        ? async () => {
            diagnostics.connected_baseline = await snapshotChromiumPage(pageCdp);
          }
        : undefined,
      afterQuietPeriod: pageCdp
        ? async () => {
            diagnostics.primary_idle_end = await snapshotChromiumPage(pageCdp);
            if (!values["collect-chromium-gc"]) return;
            // Keep forced collection and its observation outside the primary series.
            await delay(5000);
            const gcSnapshot = async () => ({
              ...(await snapshotChromiumPage(pageCdp)),
              memory: await observer.pointInTime(),
            });
            const before = await gcSnapshot();
            await pageCdp.send("HeapProfiler.collectGarbage");
            await delay(1000);
            const after = await gcSnapshot();
            diagnostics.post_workload_forced_gc = {
              minimum_wait_after_primary_ms: 5000,
              settle_after_gc_ms: 1000,
              before,
              after,
            };
          }
        : undefined,
    });
    if (webkit) {
      for (const [checkpoint, point] of Object.entries(results.memory.checkpoints)) {
        assert(
          point.roles.webkit_host?.observed_processes === 1 &&
            point.roles.webkit_content?.observed_processes === 1,
          `Missing an owned WKWebView host or WebContent PID at ${checkpoint}`,
        );
      }
    }
    report = {
      report_version: 1,
      created_at_utc: new Date().toISOString(),
      arm,
      scope: arms[arm],
      environment: {
        os: process.platform,
        os_release: release(),
        arch: process.arch,
        logical_cpus_available: availableParallelism(),
        cpu_model: cpus()[0]?.model,
        physical_memory_bytes: totalmem(),
        node: process.version,
        chromium: browser?.version(),
        webkit_build: host?.build,
        viewport,
        renderer: rendererEnvironment,
      },
      build,
      fixture,
      workload: {
        page_size: pageSize,
        deep_page_index: deepPage,
        samples_per_measured_class: samples,
        warmup_cycles: warmupCycles,
        post_revisits_idle_ms: idleMs,
        traversal: payloadOnly
          ? "SPRINT-033 command sequence and verifier with the same loopback transport. A constant page decodes each reply, checks boundary IDs, and discards it. It keeps two frame waits on settled steps, omits UI-only commands, and may finish faster."
          : "SPRINT-033 Browse traversal and verifier, including a real Next per visited page and hit testing",
      },
      ...results,
      checks: payloadOnly
        ? { ...results.checks, checked_grid_nodes: "Constant HTML document with zero grid nodes" }
        : results.checks,
      chromium_diagnostics: pageCdp ? diagnostics : undefined,
    };
  } finally {
    cleanup = await Promise.allSettled([
      worker?.stop(),
      browser?.close(),
      host?.close(),
      loopback?.close(),
    ]);
    await rm(directory, { recursive: true, force: true });
  }
  for (const result of cleanup) {
    if (result.status === "rejected") throw result.reason;
  }
  console.log(JSON.stringify(report, null, 2));
}

main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
