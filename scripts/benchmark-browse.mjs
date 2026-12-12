import assert from "node:assert/strict";
import { execFile, spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { once } from "node:events";
import { createReadStream } from "node:fs";
import { access, mkdtemp, readdir, rm } from "node:fs/promises";
import { availableParallelism, cpus, release, tmpdir, totalmem } from "node:os";
import { dirname, join } from "node:path";
import { createInterface } from "node:readline";
import { setTimeout as delay } from "node:timers/promises";
import { fileURLToPath, pathToFileURL } from "node:url";
import { parseArgs, promisify } from "node:util";
import { chromium } from "playwright-core";
import { createMemorySampler } from "./browse-bench-memory.mjs";

const root = fileURLToPath(new URL("../", import.meta.url));
export const dist = join(root, "dist");
const native = join(
  root,
  "target/release/examples",
  process.platform === "win32" ? "browse_bench.exe" : "browse_bench",
);
const origin = "https://renderer.invalid";
export const viewport = { width: 1024, height: 700 };
const rowCount = 100_000;
export const pageSize = 100;
export const lastPage = rowCount / pageSize - 1;
export const warmupCycles = 3;
const table = "bench_items";
export const deadlineMs = 10_000;
const runFile = promisify(execFile);

async function sha256(path) {
  const digest = createHash("sha256");
  for await (const chunk of createReadStream(path)) digest.update(chunk);
  return digest.digest("hex");
}

export function boundedInteger(value, name, minimum, maximum) {
  const number = Number(value);
  assert(
    /^[0-9]+$/.test(value) && number >= minimum && number <= maximum,
    `${name} must be an integer from ${minimum} to ${maximum}`,
  );
  return number;
}

export async function startNative(database) {
  const child = spawn(native, ["serve", database], {
    env: { ...process.env, TMPDIR: dirname(database) },
    stdio: ["pipe", "pipe", "inherit"],
  });
  // Watch close from the start, even if a failed renderer step ends the run.
  const closed = new Promise((resolve) => child.once("close", () => resolve(true)));
  // The write callback reports a broken pipe to the waiting request.
  child.stdin.on("error", () => {});
  const lines = createInterface({ input: child.stdout, crlfDelay: Infinity });
  const reader = lines[Symbol.asyncIterator]();
  await once(child, "spawn");

  return {
    pid: child.pid,
    async request(cmd, args) {
      // The verifier permits one command at a time, so replies need no IDs.
      await new Promise((resolve, reject) => {
        child.stdin.write(JSON.stringify({ cmd, args }) + "\n", (error) => {
          if (error) reject(error);
          else resolve();
        });
      });
      const line = await reader.next();
      assert(!line.done, `Native worker closed stdout during ${cmd}`);
      const reply = JSON.parse(line.value);
      assert(!Object.hasOwn(reply, "error"), `${cmd}: ${reply.error}`);
      assert(Object.hasOwn(reply, "value"), `Missing ${cmd} response value`);
      assert(Number.isFinite(reply.native_ms) && reply.native_ms >= 0, `Invalid ${cmd} timing`);
      return reply;
    },
    async stop() {
      const timeout = new AbortController();
      child.stdin.end();
      try {
        const stopped = await Promise.race([
          closed,
          delay(2_000, false, { signal: timeout.signal }),
        ]);
        if (!stopped) {
          child.kill("SIGKILL");
          await closed;
        }
      } finally {
        timeout.abort();
        lines.close();
      }
    },
  };
}

export function createVerifier(worker, fixture) {
  const commands = Object.create(null);
  const localStubs = new Map([
    ["load_draft", null],
    ["get_all_preferences", []],
    ["list_history", []],
    ["save_draft", null],
  ]);
  let active;
  let failure;
  let sessionId;
  let lastRequestId = 0;
  let inFlight = false;
  let rowsChecked = 0;

  async function invoke(cmd, args) {
    if (localStubs.has(cmd)) return localStubs.get(cmd);
    commands[cmd] = (commands[cmd] ?? 0) + 1;
    try {
      const expected = active?.pending.shift();
      assert(expected && cmd === expected.cmd && !inFlight, `Unexpected renderer command: ${cmd}`);
      // Discovery starts as soon as the renderer receives the connect reply.
      const expectedArgs =
        cmd === "discover"
          ? { sessionId: active.replies[0]?.value.session?.session_id }
          : expected.args;
      if (cmd === "browse_page") {
        assert(
          Number.isSafeInteger(args.requestId) && args.requestId > lastRequestId,
          "Each Browse page needs a fresh request ID",
        );
        expectedArgs.requestId = args.requestId;
        lastRequestId = args.requestId;
      }
      assert.deepEqual(args, expectedArgs, `Unexpected arguments for ${cmd}`);
      inFlight = true;
      const reply = await worker.request(cmd, args);
      active.replies.push({ cmd, ...reply });
      inFlight = false;
      return reply.value;
    } catch (error) {
      failure ??= error;
      throw new Error(`Benchmark native bridge: ${error.message}`, { cause: error });
    }
  }

  function verify({ cmd, value }, pageIndex) {
    switch (cmd) {
      case "connect_sqlite":
        assert.equal(value.status, "connected");
        assert.equal(value.session.engine, "sqlite");
        assert.equal(value.session.read_only, true);
        sessionId = value.session.session_id;
        lastRequestId = 0;
        assert(typeof sessionId === "string" && sessionId.length > 0, "Missing session ID");
        break;
      case "discover":
        assert.equal(value.truncated, false);
        assert.equal(value.objects.length, 1, "The fixture must discover exactly one object");
        assert.equal(value.objects[0].name, table);
        assert.equal(value.objects[0].kind, "table");
        assert.deepEqual(value.objects[0].columns, [], "Discovery must be lazy");
        break;
      case "describe_object":
        assert.equal(value.name, table);
        assert.equal(value.kind, "table");
        assert.deepEqual(
          value.columns.map((column) => column.name),
          fixture.columns,
          "The visible object must have the fixture columns",
        );
        break;
      case "browse_page":
        assert.equal(value.object_name, table);
        assert.equal(value.page, pageIndex);
        assert.equal(value.page_size, pageSize);
        assert.equal(value.truncated, pageIndex < lastPage);
        assert.equal(value.paging, "unstable");
        assert.equal(value.total_known, false);
        assert.deepEqual(value.columns, fixture.columns);
        assert.equal(value.rows.length, pageSize);
        for (const [offset, row] of value.rows.entries()) {
          const id = pageIndex * pageSize + offset + 1;
          assert.equal(row.length, fixture.columns.length, `Wrong row width at ID ${id}`);
          assert.equal(row[0].kind, "integer", `Wrong type at ID ${id}`);
          assert.equal(row[0].value.digits, String(id), `Wrong ID at fixture position ${id}`);
        }
        rowsChecked += value.rows.length;
        break;
      case "close_session":
        assert.equal(value, null);
        sessionId = undefined;
        break;
    }
  }

  function expectFor(action, pageIndex) {
    if (action === "connect") {
      return [{ cmd: "connect_sqlite", args: {} }, { cmd: "discover" }];
    }
    const session = { sessionId };
    if (action === "disconnect") return [{ cmd: "close_session", args: session }];
    const browse = {
      cmd: "browse_page",
      args: {
        ...session,
        request: {
          object_name: table,
          filter_column: null,
          filter_value: null,
          sort_column: null,
          sort_direction: null,
          page: pageIndex,
        },
      },
    };
    return action === "open"
      ? [{ cmd: "describe_object", args: { ...session, name: table } }, browse]
      : [browse];
  }

  return {
    async step(action, pageIndex, run) {
      if (failure) throw failure;
      const pending = expectFor(action, pageIndex);
      const replies = [];
      active = { pending, replies };
      try {
        const rendered = await run();
        if (failure) throw failure;
        assert.equal(pending.length, 0, `Missing renderer commands for ${action}`);
        assert.equal(inFlight, false, `Native command still pending after ${action}`);
        for (const reply of replies) verify(reply, pageIndex);
        return {
          rendered,
          nativeMs: Object.fromEntries(replies.map((reply) => [reply.cmd, reply.native_ms])),
        };
      } catch (error) {
        const label = pageIndex === null ? action : `${action} to page index ${pageIndex}`;
        throw new Error(`Benchmark failed at ${label}: ${(failure ?? error).message}`, {
          cause: error,
        });
      } finally {
        active = undefined;
      }
    },
    invoke,
    finish() {
      if (failure) throw failure;
      return {
        native_command_counts: commands,
        rows_checked: rowsChecked,
        largest_reply_rows: pageSize,
        unexpected_database_commands: 0,
        total_known_in_all_browse_replies: false,
      };
    },
  };
}

// Runs in the page so browser clocks cover the trigger and the resulting DOM
// without host timers or Playwright locator polling in the measured interval.
export function installRendererBenchmark(fixture) {
  const { table, pageSize, columnCount, lastPage, deadlineMs, bindingMode } = fixture;
  const decodeReply = bindingMode === "text" ? JSON.parse : undefined;
  let discoverStarted;
  window.__TAURI_INTERNALS__ = {
    invoke(cmd, args = {}) {
      if (cmd === "discover") discoverStarted = performance.now();
      const reply = window.invokeBenchmarkNative(cmd, args);
      return decodeReply ? reply.then(decodeReply) : reply;
    },
  };

  function hittable(element) {
    const rect = element.getBoundingClientRect();
    const hit = document.elementFromPoint(
      rect.left + Math.min(rect.width / 2, 8),
      rect.top + rect.height / 2,
    );
    return hit !== null && element.contains(hit);
  }

  function waitForState(probe, trigger, label) {
    return new Promise((resolve, reject) => {
      let frame;
      const observer = new MutationObserver(check);
      const timer = setTimeout(
        () => finish(new Error(`Timed out after ${deadlineMs} ms waiting for ${label}`)),
        deadlineMs,
      );

      function finish(error, result) {
        observer.disconnect();
        clearTimeout(timer);
        cancelAnimationFrame(frame);
        if (error) reject(error);
        else resolve(result);
      }

      function check() {
        try {
          const alert = document.querySelector("[role=alert]");
          if (alert?.textContent.trim()) throw new Error(alert.textContent.trim());
          const result = probe();
          if (result) finish(null, { result, at: performance.now() });
          else {
            cancelAnimationFrame(frame);
            frame = requestAnimationFrame(check);
          }
        } catch (error) {
          finish(error);
        }
      }

      observer.observe(document.body, {
        attributes: true,
        characterData: true,
        childList: true,
        subtree: true,
      });
      try {
        trigger();
        check();
      } catch (error) {
        finish(error);
      }
    });
  }

  function findButton(root, label) {
    return [...root.querySelectorAll("button")].find((item) => item.textContent.trim() === label);
  }

  const treeItem = () => document.querySelector('[role="treeitem"][data-context-target="object"]');
  const openButton = () => document.querySelector("main.connect button");

  function browseState(pageIndex) {
    const panel = document.querySelector(".workspace-pane:not([hidden]) .browse-panel");
    const pager = panel?.querySelector(".pager");
    if (pager?.querySelector("span")?.textContent.trim() !== `Page ${pageIndex + 1}`) return;
    if (findButton(pager, "Previous")?.disabled !== (pageIndex === 0)) return;
    if (findButton(pager, "Next")?.disabled !== (pageIndex === lastPage)) return;

    const grid = panel.querySelector('[role="grid"]');
    if (grid?.getAttribute("aria-rowcount") !== String(pageSize + 1)) return;
    if (grid.getAttribute("aria-colcount") !== String(columnCount)) return;
    const cell = grid.querySelector('[role="row"][aria-rowindex="2"] [aria-colindex="1"]');
    if (cell?.textContent.trim() !== String(pageIndex * pageSize + 1) || !hittable(cell)) return;
    if (!panel.querySelector(".banner").textContent.includes("Total is unknown")) return;
    const status = panel.querySelector('.results [role="status"]')?.textContent.trim();
    const expected =
      pageIndex === lastPage
        ? `End of this browse result (${pageSize} rows on the page).`
        : `Showing ${pageSize} rows; more rows may exist after this page.`;
    if (status === expected) return grid;
  }

  function nodeCount(root) {
    const walker = document.createTreeWalker(root, NodeFilter.SHOW_ALL);
    let count = 1;
    while (walker.nextNode()) count++;
    return count;
  }

  window.runBenchmarkStep = async ({ action, pageIndex, settle }) => {
    let trigger;
    let probe;
    const label = pageIndex === null ? action : `display of page ${pageIndex + 1}`;
    switch (action) {
      case "connect":
        discoverStarted = undefined;
        trigger = () => openButton()?.click();
        probe = () => {
          const name = treeItem()?.querySelector(".objname");
          if (name?.textContent.trim() === table && hittable(name)) return name;
        };
        break;
      case "disconnect":
        trigger = () => findButton(document, "Disconnect")?.click();
        probe = openButton;
        break;
      case "open": {
        const item = treeItem();
        if (!item) throw new Error("Cannot open Browse before the schema tree arrives");
        item.focus();
        trigger = () =>
          item.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
        probe = () => browseState(pageIndex);
        break;
      }
      default: {
        const button = findButton(document.querySelector(".browse-panel .pager"), action);
        if (!button || button.disabled)
          throw new Error(`${action} is not available before ${label}`);
        trigger = () => button.click();
        probe = () => browseState(pageIndex);
      }
    }

    let started;
    // Start immediately before dispatching the real control event.
    const visible = await waitForState(
      probe,
      () => {
        started = performance.now();
        trigger();
      },
      label,
    );
    let visibleGrid = visible.result;
    let settledAt;
    if (settle) {
      settledAt = await new Promise((resolve) =>
        requestAnimationFrame(() => requestAnimationFrame(() => resolve(performance.now()))),
      );
      visibleGrid = probe();
      if (!visibleGrid) throw new Error(`${label} was lost while the rendered layout was settling`);
    }
    const timings = { visible_ms: visible.at - started };
    if (settle) timings.settled_ms = settledAt - started;
    if (action === "connect") {
      if (discoverStarted === undefined) throw new Error("Missing renderer discover invocation");
      timings.discover_to_visible_ms = visible.at - discoverStarted;
      timings.discover_to_settled_ms = settledAt - discoverStarted;
    }
    return {
      timings,
      gridNodes: pageIndex === null ? 0 : nodeCount(visibleGrid.parentElement),
    };
  };
}

export function rendererBenchmarkConfig(fixture) {
  return { table, pageSize, columnCount: fixture.columns.length, lastPage, deadlineMs };
}

export async function installBrowser(browser, verifier, fixture, { bindingMode = "object" } = {}) {
  const page = await browser.newPage({ viewport });
  page.setDefaultTimeout(deadlineMs);
  // Serve exactly the built assets through Playwright. No web server or remote
  // request is needed, including the optional installed-help probe.
  await page.route("**/*", (route) => {
    const url = new URL(route.request().url());
    const asset = url.pathname === "/" ? "index.html" : url.pathname.slice(1);
    if (url.origin === origin && /^(index\.html|assets\/[\w.-]+)$/.test(asset)) {
      return route.fulfill({ path: join(dist, asset) });
    }
    return route.fulfill({ status: 404, body: "" });
  });
  const errors = [];
  page.on("pageerror", (error) => errors.push(error));
  const invoke =
    bindingMode === "text"
      ? async (_, cmd, args) => JSON.stringify(await verifier.invoke(cmd, args))
      : (_, cmd, args) => verifier.invoke(cmd, args);
  await page.exposeBinding("invokeBenchmarkNative", invoke);
  await page.addInitScript(installRendererBenchmark, {
    ...rendererBenchmarkConfig(fixture),
    bindingMode,
  });
  await page.goto(origin);
  await page.getByRole("button", { name: "Open SQLite Database", exact: true }).waitFor();
  return { page, errors };
}

function summarize(samples) {
  const percentiles = (values) => {
    const ordered = values.toSorted((a, b) => a - b);
    const rank = (p) => ordered[Math.ceil(p * ordered.length) - 1];
    return { p50: rank(0.5), p95: rank(0.95), max: ordered.at(-1) };
  };
  return {
    sample_count: samples.length,
    statistics: Object.fromEntries(
      Object.keys(samples[0]).map((key) => [
        key,
        percentiles(samples.map((sample) => sample[key])),
      ]),
    ),
    samples,
  };
}

export async function runBrowseTraversal(
  verifier,
  runStep,
  checkErrors,
  memory,
  { samples, deepPage, idleMs = 500, beforeBrowse, afterQuietPeriod },
) {
  let largestGrid = 0;

  async function act(action, pageIndex = null, settle = true) {
    const result = await verifier.step(action, pageIndex, () =>
      runStep({ action, pageIndex, settle }),
    );
    checkErrors();
    largestGrid = Math.max(largestGrid, result.rendered.gridNodes);
    assert(largestGrid <= 3_000, `Grid DOM has ${largestGrid} nodes after ${action} ${pageIndex}`);
    const { rendered, nativeMs } = result;
    switch (action) {
      case "connect":
        return {
          ...rendered.timings,
          native_connect_ms: nativeMs.connect_sqlite,
          native_discover_ms: nativeMs.discover,
        };
      case "disconnect":
        return;
      default:
        return {
          ...rendered.timings,
          native_browse_ms: nativeMs.browse_page,
          ...(action === "open" && { native_on_open_describe_ms: nativeMs.describe_object }),
        };
    }
  }

  async function openAndNext(schema) {
    return { schema, first_page: await act("open", 0), next_page: await act("Next", 1) };
  }

  const initialSchema = await act("connect");
  await memory.start();
  let memoryStopped = false;
  try {
    await beforeBrowse?.();
    memory.setPhase?.("initial_and_warmup");
    console.error("Running initial navigation and three warmup cycles.");
    const initial = await openAndNext(initialSchema);
    const warmup = [];
    for (let index = 0; index < warmupCycles; index++) {
      await act("disconnect");
      warmup.push(await openAndNext(await act("connect")));
    }

    memory.setPhase?.("measured_first_and_next");
    console.error(`Measuring schema, first page and next page over ${samples} cycles.`);
    const near = { schema: [], first_page: [], next_page: [] };
    for (let index = 0; index < samples; index++) {
      await act("disconnect");
      const sample = await openAndNext(await act("connect"));
      for (const key of Object.keys(near)) near[key].push(sample[key]);
    }
    await memory.sample("after_first_and_next");

    memory.setPhase?.("deep_traversal");
    console.error(`Traversing the Browse pager to page index ${deepPage}.`);
    for (let pageIndex = 2; pageIndex < deepPage; pageIndex++) {
      await act("Next", pageIndex, false);
      if (pageIndex % 250 === 0) console.error(`Verified page index ${pageIndex}.`);
    }
    const deepFirstArrival = await act("Next", deepPage);
    await memory.sample("after_deep_traversal");

    memory.setPhase?.("deep_revisits");
    console.error(`Measuring ${samples} revisits to page index ${deepPage}.`);
    const deepRevisits = [];
    for (let index = 0; index < samples; index++) {
      await act("Previous", deepPage - 1, false);
      deepRevisits.push(await act("Next", deepPage));
    }
    await memory.sample("after_deep_revisits");

    // Give queued effects a last chance to expose unexpected requests. This
    // pause is outside the latency sample vectors.
    memory.setPhase?.("idle");
    await delay(500);
    if (idleMs > 500) {
      await memory.sample("after_500ms_idle");
      await delay(idleMs - 500);
      await memory.sample("after_idle");
    }
    checkErrors();
    const verified = verifier.finish();
    const connectCount = 1 + warmupCycles + samples;
    const browseCount = 2 * connectCount + deepPage - 1 + 2 * samples;
    assert.deepEqual(
      { ...verified.native_command_counts },
      {
        connect_sqlite: connectCount,
        discover: connectCount,
        describe_object: connectCount,
        browse_page: browseCount,
        close_session: connectCount - 1,
      },
    );
    assert.equal(verified.rows_checked, browseCount * pageSize);
    const checks = {
      ...verified,
      largest_sampled_grid_dom_nodes: largestGrid,
      max_allowed_grid_dom_nodes: 3_000,
      checked_grid_nodes: "Whole scroller subtree, including text and comment nodes",
      end_of_browse_verified: deepPage === lastPage,
      no_count_evidence:
        "Only expected database commands were observed, every page reported total_known=false, and the production browse compiler emits a generated SELECT without COUNT. No SQL tracing was added.",
    };
    const rss = await memory.stop();
    memoryStopped = true;
    await afterQuietPeriod?.();
    checkErrors();
    return {
      initial,
      warmup,
      measured: {
        schema: summarize(near.schema),
        first_page: summarize(near.first_page),
        next_page: summarize(near.next_page),
        deep_page_first_arrival: deepFirstArrival,
        deep_page_revisits: summarize(deepRevisits),
      },
      checks,
      memory: rss,
    };
  } catch (error) {
    if (!memoryStopped) await memory.stop().catch(() => {});
    throw error;
  }
}

export async function snapshotChromiumPage(session) {
  const [heap_usage, dom_counters] = await Promise.all([
    session.send("Runtime.getHeapUsage"),
    session.send("Memory.getDOMCounters"),
  ]);
  return { heap_usage, dom_counters };
}

export async function prepareBrowseFixture({ includeRenderer = true } = {}) {
  await access(native).catch(() => {
    throw new Error(
      "Build the release worker with cargo build --release -p db900db-desktop --example browse_bench",
    );
  });
  const build = { native_worker_sha256: await sha256(native) };
  if (includeRenderer) {
    await access(join(dist, "index.html")).catch(() => {
      throw new Error("Build the production renderer assets with npm run build");
    });
    const assets = (await readdir(join(dist, "assets"))).sort();
    build.renderer_asset_sha256 = Object.fromEntries(
      await Promise.all(
        ["index.html", ...assets.map((asset) => "assets/" + asset)].map(async (asset) => [
          asset,
          await sha256(join(dist, asset)),
        ]),
      ),
    );
  }
  const directory = await mkdtemp(join(tmpdir(), "db900db-browse-bench-"));
  const database = join(directory, "browse.sqlite");
  try {
    console.error("Seeding and checking the synthetic SQLite fixture.");
    const { stdout } = await runFile(native, ["seed", database], { timeout: 60_000 });
    const fixture = JSON.parse(stdout);
    assert.equal(fixture.table, table);
    assert.equal(fixture.row_count, rowCount);
    assert.equal(fixture.min_id, 1);
    assert.equal(fixture.max_id, rowCount);
    assert.equal(fixture.columns[0], "id");
    fixture.sha256 = await sha256(database);
    return { build, directory, database, fixture };
  } catch (error) {
    await rm(directory, { recursive: true, force: true });
    throw error;
  }
}

async function main() {
  const { values } = parseArgs({
    options: {
      samples: { type: "string", default: "40" },
      "deep-page": { type: "string", default: String(lastPage) },
      help: { type: "boolean", short: "h" },
    },
  });
  if (values.help) {
    console.log("Usage: node scripts/benchmark-browse.mjs [--samples 40] [--deep-page 999]");
    return;
  }
  const samples = boundedInteger(values.samples, "--samples", 1, 1000);
  const deepPage = boundedInteger(values["deep-page"], "--deep-page", 2, lastPage);
  const { build, directory, database, fixture } = await prepareBrowseFixture();
  let browser;
  let worker;
  try {
    browser = await chromium.launch();
    worker = await startNative(database);
    const verifier = createVerifier(worker, fixture);
    const { page, errors } = await installBrowser(browser, verifier, fixture);
    const cdp = await browser.newBrowserCDPSession();
    const { processInfo } = await cdp.send("SystemInfo.getProcessInfo");
    await cdp.detach();
    const browserPid = processInfo.find((process) => process.type === "browser")?.id;
    assert(Number.isInteger(browserPid), "Chromium did not report its browser PID");
    const results = await runBrowseTraversal(
      verifier,
      (args) => page.evaluate((args) => window.runBenchmarkStep(args), args),
      () => assert.equal(errors.length, 0, errors[0]?.message),
      createMemorySampler(worker.pid, browserPid),
      { samples, deepPage },
    );
    console.log(
      JSON.stringify(
        {
          report_version: 1,
          created_at_utc: new Date().toISOString(),
          scope:
            "Development baseline using headless Chromium and the release native SQLite app core via stdio",
          environment: {
            os: process.platform,
            os_release: release(),
            arch: process.arch,
            logical_cpus_available: availableParallelism(),
            cpu_model: cpus()[0]?.model,
            physical_memory_bytes: totalmem(),
            node: process.version,
            chromium: browser.version(),
            viewport,
          },
          build,
          fixture,
          workload: {
            page_size: pageSize,
            deep_page_index: deepPage,
            samples_per_measured_class: samples,
            warmup_cycles: warmupCycles,
            cache:
              "First-use cycle starts with fresh Chromium/native processes and a newly seeded file. OS cache stays enabled, and fixture creation and hashing can warm it. Warmup and measured shallow cycles use a fresh SQLite session each time in the same processes. Deep traversal and revisits reuse one session.",
            ordering:
              "Default Browse with no filter or explicit sort. Fixture IDs alias SQLite rowid; this run checks every returned ID, while the UI reports unstable offset paging.",
            traversal:
              "One actual Next per visited page. Intermediate steps wait for the expected visible grid but omit frame-settle timing and sample storage.",
            shortcuts:
              "Connect/Disconnect and Next/Previous use their DOM button handlers. Opening Browse dispatches Enter on the fixture treeitem. The harness replaces the native file chooser, Tauri IPC and unrelated preferences/draft/history UI commands. Native Browse records history in an isolated metadata store.",
          },
          timing: {
            unit: "ms",
            percentile: "Nearest rank (ceil(p * n)); warmup and the first-use cycle are excluded.",
            visible_ms:
              "Chromium performance.now from UI event dispatch to the expected hit-testable schema item or first grid cell with correct page metadata.",
            settled_ms:
              "Same start through two requestAnimationFrame callbacks after the hit-test succeeds, followed by another state check. This measures a paint opportunity.",
            discover_to_visible_ms:
              "Chromium performance.now from renderer discover invoke to visibility of the fixture schema tree item.",
            discover_to_settled_ms:
              "Chromium performance.now from renderer discover invoke to the same settled frame.",
            native:
              "Rust worker elapsed time around the app command before JSON serialization and stdio transport. Native Browse includes its own metadata read and history write; native_on_open_describe_ms is the separate renderer-triggered Describe.",
          },
          ...results,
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
