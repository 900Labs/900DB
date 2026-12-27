import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { resolve } from "node:path";
import { after, before, test } from "node:test";
import axe from "axe-core";
import { chromium } from "playwright-core";

let browser;
before(async () => {
  browser = await chromium.launch();
});
after(async () => {
  await browser?.close();
});

const firstValue = "x".repeat(159) + "😀" + "é".repeat(5000);

async function connectedPage(t, connect = true, delayDraft = false) {
  const page = await browser.newPage({ viewport: { width: 1024, height: 700 } });
  t.after(() => page.close());
  page.setDefaultTimeout(5000);
  // Intercept the whole origin, including the optional installed-help probe.
  await page.route("**/*", (route) => {
    const url = new URL(route.request().url());
    const asset = url.pathname === "/" ? "index.html" : url.pathname.slice(1);
    if (
      url.origin === "https://renderer.invalid" &&
      /^(index\.html|assets\/[\w.-]+)$/.test(asset)
    ) {
      return route.fulfill({ path: resolve("dist", asset) });
    }
    return route.fulfill({ status: 404, body: "" });
  });
  await page.addInitScript(({ text, delayDraft }) => {
    const columns = Array.from({ length: 90 }, (_, i) => "column_" + i);
    const object = { name: "items", kind: "table", columns: [] };
    const rows = Array.from({ length: 240 }, (_, r) =>
      columns.map((_, c) => ({
        kind: "text",
        value: r === 0 && c === 0 ? text : r + "," + c,
      })),
    );
    let offset = 0;
    window.exportStatus = "cancelled";
    window.starts = 0;
    window.helpOpens = [];
    Object.defineProperty(navigator, "clipboard", {
      value: {
        writeText: async (value) => {
          window.copied = value;
        },
      },
    });
    function batch() {
      const part = rows.slice(offset, offset + 100);
      offset += part.length;
      return {
        columns,
        rows: part,
        truncated: offset < rows.length,
        next_token: offset < rows.length ? String(offset) : null,
      };
    }
    window.isTauri = true;
    const callbacks = [];
    window.shutdownReplies = [];
    window.__TAURI_INTERNALS__ = {
      transformCallback: (callback) => callbacks.push(callback) - 1,
      invoke: async (cmd, args) => {
        switch (cmd) {
          case "help_open":
            window.helpOpens.push(args.page);
            return;
          case "watch_draft_shutdown": {
            const receive = callbacks[args.channel.id];
            let index = 0;
            window.requestShutdown = (message) => receive({ index: index++, message });
            return;
          }
          case "resolve_draft_shutdown":
            window.shutdownReplies.push(args);
            return;
          case "connect_sqlite":
            return {
              status: "connected",
              session: { session_id: "fixture", engine: "sqlite", read_only: true },
            };
          case "load_draft":
            if (delayDraft) await new Promise((resolve) => { window.releaseDraft = resolve; });
            return "SELECT * FROM items";
          case "save_draft":
            return;
          case "discover":
            return { objects: [object, { ...object, name: "other_table" }], truncated: false };
          case "describe_object":
            return object;
          case "get_all_preferences":
          case "list_history":
            return [];
          case "review_statement":
            return {
              class: "read_only",
              review_id: null,
              primary_verb: "SELECT",
              multi_statement: false,
              destructive: false,
            };
          case "start_query":
            offset = 0;
            window.starts++;
            return batch();
          case "next_batch":
            if (args.token !== String(offset)) throw new Error("Wrong preview token");
            return batch();
          case "browse_page":
            return {
              object_name: "items",
              columns,
              rows: rows.slice(0, 100),
              page: 0,
              page_size: 100,
              truncated: false,
              paging: "unstable",
              total_known: false,
            };
          case "export_query":
            return {
              status: window.exportStatus,
              summary: { rows_written: 1, bytes_written: 13, format: "csv", truncated: false },
            };
          default:
            throw new Error("Unexpected native command: " + cmd);
        }
      },
    };
  }, { text: firstValue, delayDraft });
  await page.goto("https://renderer.invalid");
  await page.getByText("Open a SQLite file (Mod+O). New sessions start read-only.").waitFor();
  if (!connect) return page;
  await page.keyboard.press("Control+o");
  await page.locator("textarea.sql").waitFor();
  return page;
}

test("built palette uses cached titles and F1 follows the bundled help state", async (t) => {
  const page = await connectedPage(t, false);
  const installed = existsSync("dist/help/index.html");
  const index = "dist/help/search/search_index.json";
  let indexed = false;
  if (installed && existsSync(index)) {
    const raw = readFileSync(index, "utf8");
    try {
      const docs = JSON.parse(raw)?.docs;
      indexed = Array.isArray(docs) && docs.some(
        (doc) => doc?.location === "development/performance-budget/" && doc.title === "Performance budget",
      );
    } catch (error) {
      if (!(error instanceof SyntaxError)) throw error;
    }
  }
  await page.keyboard.press("Control+k");
  const search = page.getByRole("combobox", { name: /Search commands/ });
  await search.fill("Performance budget");
  const topic = page.getByRole("option", { name: "Performance budget", exact: true });
  if (indexed) {
    await topic.waitFor();
    await search.press("Enter");
    await page.waitForFunction(() => window.helpOpens.length === 1);
    assert.deepEqual(await page.evaluate(() => window.helpOpens), [
      "help/development/performance-budget/index.html",
    ]);
  } else {
    assert.equal(await topic.count(), 0);
    await search.press("Escape");
  }
  await search.waitFor({ state: "hidden" });
  await page.keyboard.press("F1");
  const expected = indexed ? ["help/development/performance-budget/index.html"] : [];
  if (installed) {
    expected.push(null);
    await page.waitForFunction((n) => window.helpOpens.length === n, expected.length);
  }
  assert.deepEqual(await page.evaluate(() => window.helpOpens), expected);
  assert.deepEqual(await page.evaluate(() => performance.getEntriesByType("resource")
    .filter((e) => new URL(e.name).pathname.startsWith("/help/")).map((e) => e.name)), []);
});

async function openGrid(page, pane) {
  if (pane === "Query") {
    await page.locator("textarea.sql").focus();
    await page.keyboard.press("Control+Enter");
  } else {
    await page.getByRole("treeitem").first().focus();
    await page.keyboard.press("Enter");
  }
  const grid = page.getByRole("grid");
  await grid.getByRole("gridcell").first().waitFor();
  return grid;
}

test("Query distinguishes no results from a first row too wide for a batch", async (t) => {
  const page = await connectedPage(t);
  await page.evaluate(() => {
    const base = window.__TAURI_INTERNALS__.invoke;
    window.__TAURI_INTERNALS__.invoke = async (command, args) => {
      if (command !== "start_query") return base(command, args);
      const columns = Array.from({ length: 10 }, (_, i) => "value_" + i);
      return { columns, rows: [], truncated: ++window.starts === 1, next_token: null };
    };
  });

  const run = page.getByRole("button", { name: "Run", exact: true });
  const results = page.locator(".query-panel .results");
  await run.click();
  await results.getByRole("status").filter({
    hasText: "The first row exceeds the estimated 512 KiB batch limit. Select fewer columns.",
  }).waitFor();
  assert.equal(await page.getByText(/Query complete|No rows returned/).count(), 0);
  await run.click();
  await results.getByText("No rows returned.").waitFor();
  await page.getByRole("status").filter({ hasText: "Query complete. 0 rows returned." }).waitFor();
  assert.equal(await results.getByRole("status").count(), 0);
});

async function mockThousandRowPreview(page, truncatedRun) {
  await page.evaluate((truncatedRun) => {
    const base = window.__TAURI_INTERNALS__.invoke;
    window.__TAURI_INTERNALS__.invoke = async (command, args) => {
      if (command !== "start_query" && command !== "next_batch") return base(command, args);
      if (command === "start_query") window.starts++;
      const offset = command === "start_query" ? 0 : Number(args.token);
      const rows = Array.from({ length: 100 }, (_, i) => [{ kind: "text", value: String(offset + i) }]);
      const next = offset + rows.length;
      return {
        columns: ["id"], rows,
        truncated: next < 1000 || window.starts === truncatedRun,
        next_token: next < 1000 ? String(next) : null,
      };
    };
  }, truncatedRun);
}

test("Query distinguishes exactly 1,000 rows from an excluded next row", async (t) => {
  const page = await connectedPage(t);
  await mockThousandRowPreview(page, 2);
  const grid = await openGrid(page, "Query");
  await page.getByRole("status").filter({ hasText: "Query complete. 1000 rows returned." }).waitFor();
  assert.equal(await grid.getAttribute("aria-rowcount"), "1001");
  assert.equal(await page.getByText(/More rows exist/).count(), 0);

  await page.getByRole("button", { name: "Run", exact: true }).click();
  await page.getByRole("status").filter({ hasText: "Showing the first 1000 rows. More rows exist." }).waitFor();
  assert.equal(await grid.getAttribute("aria-rowcount"), "1001");
  assert.equal(await page.getByText(/Query complete/).count(), 0);
});

test("Browse enables Next on a short page and stops on an exact 100-row page", async (t) => {
  const page = await connectedPage(t);
  await page.evaluate(() => {
    const base = window.__TAURI_INTERNALS__.invoke;
    window.__TAURI_INTERNALS__.invoke = async (command, args) => {
      if (command !== "browse_page") return base(command, args);
      const page = args.request.page;
      const columns = ["id", "a", "b", "c", "d", "e"];
      // One wide row per page. The remaining small rows fit on page two.
      const rows = Array.from({ length: page === 0 ? 1 : 100 }, (_, i) => [
        { kind: "text", value: String(page + i + 1) },
        ...columns.slice(1).map(() => ({ kind: "text", value: i === 0 ? "x".repeat(60 * 1024) : "" })),
      ]);
      return { ...(await base(command, args)), columns, rows, page, truncated: page === 0 };
    };
  });
  const grid = await openGrid(page, "Browse");
  const next = page.getByRole("button", { name: "Next", exact: true });
  const status = page.locator(".browse-panel .results").getByRole("status");
  await page.getByRole("status").filter({ hasText: "A page holds up to 100 rows or an estimated 512 KiB." }).waitFor();
  assert.match(await status.textContent(), /Showing 1 row; more rows may exist/);
  assert.ok(await next.isEnabled());
  await next.click();
  await status.filter({ hasText: "End of this browse result (100 rows on the page)." }).waitFor();
  assert.equal(await grid.getByRole("gridcell").first().textContent(), "2");
  assert.equal(await grid.getAttribute("aria-rowcount"), "101");
  assert.ok(await next.isDisabled());
});

test("a terminal byte-limited reply keeps earlier rows and stops pulling", async (t) => {
  const page = await connectedPage(t);
  await page.evaluate(() => {
    const base = window.__TAURI_INTERNALS__.invoke;
    window.pulls = [];
    window.__TAURI_INTERNALS__.invoke = async (command, args) => {
      if (command === "export_query") throw new Error("Export failed.");
      if (command === "next_batch") {
        window.pulls.push(args.token);
        if (window.pulls.length > 1) throw new Error("no remaining batch");
        return { columns: [], rows: [], truncated: true, next_token: null };
      }
      return base(command, args);
    };
  });
  const grid = await openGrid(page, "Query");
  const limited = page.getByRole("status").filter({ hasText: "Showing the first 100 rows. More rows exist." });
  await limited.waitFor();
  assert.match(await limited.textContent(), /Each batch holds up to 100 rows or an estimated 512 KiB/);
  assert.match(await limited.textContent(), /The preview holds up to 1,000 rows or an estimated 8 MiB/);
  assert.deepEqual(await page.evaluate(() => window.pulls), ["100"]);
  assert.equal(await grid.getAttribute("aria-rowcount"), "101");
  assert.equal(await page.locator(".query-panel [role=alert]").count(), 0);
  assert.ok(await page.getByRole("button", { name: "Run", exact: true }).isEnabled());

  await page.getByRole("button", { name: "Export query SQL" }).click();
  await page.getByRole("alert").filter({ hasText: "Export failed." }).waitFor();
  assert.ok(await limited.isVisible(), "an unrelated export failure does not change the preview outcome");
});

test("a refused continuation keeps partial rows and waits for an explicit new Run", async (t) => {
  const page = await connectedPage(t);
  await page.evaluate(() => {
    const base = window.__TAURI_INTERNALS__.invoke;
    const history = [];
    window.pulls = [];
    window.__TAURI_INTERNALS__.invoke = async (command, args) => {
      if (command === "list_history") return [...history];
      if (command === "next_batch") {
        window.pulls.push(args.token);
        if (window.starts === 1) {
          history.push({ sql: "SELECT * FROM items", kind: "read", outcome: "failed", executed_at: 1 });
          throw new Error("A schema or session mode command is in progress. Wait for it to finish, then try again.");
        }
      }
      return base(command, args);
    };
  });
  await page.getByRole("button", { name: "Activity", exact: true }).click();
  const activity = page.getByRole("region", { name: "Activity" });
  await activity.getByText("No activity yet.").waitFor();
  const grid = await openGrid(page, "Query");
  const alert = page.locator(".query-panel [role=alert]");
  await alert.filter({ hasText: "try again" }).waitFor();
  await page.getByRole("status").filter({ hasText: "Preview incomplete. Showing 100 rows." }).waitFor();
  assert.equal(await page.getByText(/More rows exist/).count(), 0);
  await activity.getByText("failed", { exact: true }).waitFor();
  await settle(page);
  assert.equal(await grid.getAttribute("aria-rowcount"), "101");
  assert.deepEqual(await page.evaluate(() => [window.starts, ...window.pulls]), [1, "100"]);
  await page.getByRole("button", { name: "Run", exact: true }).click();
  await page.locator('.query-panel [role=grid][aria-rowcount="241"]').waitFor();
  assert.equal(await alert.count(), 0);
  assert.deepEqual(await page.evaluate(() => [window.starts, ...window.pulls]), [2, "100", "100", "200"]);
});

test("clearing a visible preview discards an in-flight reply", async (t) => {
  const page = await connectedPage(t);
  await page.evaluate(() => {
    const base = window.__TAURI_INTERNALS__.invoke;
    window.pulls = 0;
    window.__TAURI_INTERNALS__.invoke = async (command, args) => {
      if (command === "next_batch" && ++window.pulls === 1) {
        await new Promise((resolve) => {
          window.releasePull = resolve;
        });
      }
      return base(command, args);
    };
  });
  const grid = await openGrid(page, "Query");
  await page.getByText("Loading more…").waitFor();
  await page.getByRole("menubar").getByText("Query", { exact: true }).click();
  await page.getByRole("menuitem", { name: /Clear result/ }).click();
  await grid.waitFor({ state: "hidden" });
  await page.evaluate(() => window.releasePull());
  await settle(page);
  assert.equal(await page.evaluate(() => window.pulls), 1);
  assert.equal(await grid.count(), 0);
  assert.equal(await page.locator("textarea.sql").inputValue(), "SELECT * FROM items");
});

async function expectPendingCancel(page, operation) {
  const pending = page.getByRole("status").filter({ hasText: operation + " cancellation requested." });
  await pending.waitFor({ timeout: 2000 });
  assert.ok(await pending.evaluate((element) => {
    const rect = element.getBoundingClientRect();
    return rect.left >= 0 && rect.top >= 0 && rect.right <= innerWidth && rect.bottom <= innerHeight;
  }), operation + " cancellation must be visible in the viewport");
  return pending;
}

test("Browse cancellation works while the editor is waiting for its draft", async (t) => {
  const page = await connectedPage(t, false, true);
  await page.evaluate(() => {
    const base = window.__TAURI_INTERNALS__.invoke;
    window.cancels = 0;
    window.__TAURI_INTERNALS__.invoke = async (command, args) => {
      if (command === "browse_page") {
        await new Promise((resolve) => { window.finishPage = resolve; });
      }
      if (command === "cancel_operation") {
        window.cancels++;
        return;
      }
      return base(command, args);
    };
  });
  await page.keyboard.press("Control+o");
  await page.getByRole("treeitem").first().press("Enter");
  await page.waitForFunction(() => typeof window.finishPage === "function");
  assert.equal(await page.locator("textarea.sql").count(), 0);
  await page.keyboard.press("Control+.");
  const pending = await expectPendingCancel(page, "Browse");
  assert.equal(await page.evaluate(() => window.cancels), 1);
  await page.getByText("Loading page…", { exact: true }).waitFor();
  // The page can still win the race after Cancel has acknowledged the request.
  await page.evaluate(() => window.finishPage());
  await page.getByRole("gridcell").first().waitFor();
  assert.equal(await pending.count(), 0);
  assert.equal(await page.getByRole("alert").count(), 0);
  const run = (await menu(page, "Query")).getByRole("menuitem", { name: /^Run current/ });
  assert.equal(await run.getAttribute("aria-disabled"), "true");
  await page.keyboard.press("Escape");
  await page.evaluate(() => window.releaseDraft());
  await page.getByRole("tab", { name: "Query", exact: true }).click();
  await page.locator("textarea.sql").waitFor();
  assert.ok(await page.getByRole("button", { name: "Run", exact: true }).isEnabled());
});

for (const prerequisite of ["review_statement", "describe_object"]) {
  test("Cancel prevents a late " + prerequisite + " reply from starting a read", async (t) => {
    const page = await connectedPage(t);
    await page.evaluate((prerequisite) => {
      const base = window.__TAURI_INTERNALS__.invoke;
      window.actions = [];
      window.reviews = [];
      window.__TAURI_INTERNALS__.invoke = async (command, args) => {
        if (command === "review_statement") window.reviews.push(args.previewId);
        if (command === "start_query") window.startedId = args.previewId;
        if (command === prerequisite && !window.releasePrerequisite) {
          await new Promise((resolve) => { window.releasePrerequisite = resolve; });
        }
        if (["start_query", "browse_page", "cancel_operation"].includes(command)) {
          window.actions.push(command);
        }
        return base(command, args);
      };
    }, prerequisite);
    const query = prerequisite === "review_statement";
    const run = page.getByRole("button", { name: "Run", exact: true });
    if (query) await run.click();
    else await page.getByRole("treeitem").first().press("Enter");
    await page.waitForFunction(() => typeof window.releasePrerequisite === "function");
    if (query) await page.getByRole("button", { name: "Cancel", exact: true }).click();
    else await page.keyboard.press("Control+.");
    await page.evaluate(() => window.releasePrerequisite());
    await settle(page);
    assert.deepEqual(await page.evaluate(() => window.actions), []);
    assert.equal(await page.getByRole("grid").count(), 0);

    // Only the explicit retry may start a read.
    if (query) await run.click();
    else await page.getByRole("button", { name: "Apply", exact: true }).click();
    await page.getByRole("gridcell").first().waitFor();
    assert.deepEqual(await page.evaluate(() => window.actions), [query ? "start_query" : "browse_page"]);
    if (query) {
      const [old, retry, started] = await page.evaluate(() => [...window.reviews, window.startedId]);
      assert.ok(Number.isSafeInteger(old) && Number.isSafeInteger(retry) && retry > old);
      assert.equal(started, retry);
    }
  });
}

async function overlapReads(t, queryCommand, browseCommand) {
  const page = await connectedPage(t);
  await page.evaluate(({ queryCommand, browseCommand }) => {
    const base = window.__TAURI_INTERNALS__.invoke;
    window.readCalls = [];
    window.readReplies = {};
    window.__TAURI_INTERNALS__.invoke = async (command, args) => {
      if (["review_statement", "describe_object", "start_query", "browse_page",
        "next_batch", "cancel_operation"].includes(command)) {
        const { sessionId, previewId, requestId } = args;
        const identity = command === "browse_page" ? { sessionId, requestId }
          : command === "describe_object" ? { sessionId }
          : command === "cancel_operation" ? args
          : { sessionId, previewId };
        window.readCalls.push([command, identity]);
      }
      if ([queryCommand, browseCommand].includes(command) && !window.readReplies[command]) {
        await new Promise((resolve, reject) => {
          window.readReplies[command] = { resolve, reject };
        });
      }
      if (command === "cancel_operation") return;
      if (command === "start_query") {
        return {
          columns: ["id"], rows: [[{ kind: "text", value: "Query result" }]],
          truncated: false, next_token: null,
        };
      }
      return base(command, args);
    };
  }, { queryCommand, browseCommand });
  await page.getByRole("button", { name: "Run", exact: true }).click();
  await page.waitForFunction((cmd) => !!window.readReplies[cmd], queryCommand);
  await page.getByRole("treeitem").first().press("Enter");
  await page.waitForFunction((cmd) => !!window.readReplies[cmd], browseCommand);
  const browseTab = page.getByRole("tab", { name: "Browse", exact: true });
  const queryTab = page.getByRole("tab", { name: "Query", exact: true });
  assert.equal(await browseTab.getAttribute("aria-selected"), "true");
  await page.getByText("Loading page…", { exact: true }).waitFor();
  const calls = () => page.evaluate(() => window.readCalls);
  const [[, { previewId }]] = await calls();
  assert.ok(Number.isSafeInteger(previewId));
  return { page, browseTab, queryTab, calls, previewId };
}

test("Cancel routing stops a visible Browse description and preserves Query review", async (t) => {
  const { page, browseTab, queryTab, calls, previewId } =
    await overlapReads(t, "review_statement", "describe_object");
  const expected = [
    ["review_statement", { sessionId: "fixture", previewId }],
    ["describe_object", { sessionId: "fixture" }],
  ];
  assert.deepEqual(await calls(), expected);

  await page.keyboard.down("Control");
  await page.keyboard.down(".");
  await page.getByRole("status").filter({ hasText: "Browse cancelled before reading rows." }).waitFor();
  // A second keydown without a keyup is an auto-repeat, not another Cancel.
  await page.keyboard.down(".");
  await page.keyboard.up(".");
  await page.keyboard.up("Control");
  await page.evaluate(() => window.readReplies.describe_object.resolve());
  await settle(page);
  assert.deepEqual(await calls(), expected, "the cancelled description must not start a page");
  await page.getByText("Refresh the page to load rows.", { exact: true }).waitFor();
  assert.equal(await page.getByRole("grid").count(), 0);

  await queryTab.click();
  await page.getByRole("button", { name: "Running…", exact: true }).waitFor();
  await page.evaluate(() => window.readReplies.review_statement.resolve());
  await page.getByRole("gridcell", { name: "Query result", exact: true }).waitFor();
  assert.ok(await page.getByRole("button", { name: "Run", exact: true }).isEnabled());
  await browseTab.click();
  await page.getByText("Refresh the page to load rows.", { exact: true }).waitFor();
  assert.equal(await page.getByRole("grid").count(), 0);
  assert.deepEqual(await calls(), [...expected, ["start_query", { sessionId: "fixture", previewId }]]);
});

for (const visiblePane of ["Browse", "Query"]) {
  test("Cancel routing stops visible " + visiblePane + " before the other running read", async (t) => {
    const { page, browseTab, queryTab, calls, previewId } =
      await overlapReads(t, "start_query", "browse_page");
    const [, { requestId }] = (await calls()).at(-1);
    assert.ok(Number.isSafeInteger(requestId) && requestId > 0, "Browse must carry a request ID");
    const pageTarget = { sessionId: "fixture", requestId };
    const queryTarget = { sessionId: "fixture", previewId };
    const expected = [
      ["review_statement", queryTarget],
      ["start_query", queryTarget],
      ["describe_object", { sessionId: "fixture" }],
      ["browse_page", pageTarget],
    ];
    assert.deepEqual(await calls(), expected);

    const browseFirst = visiblePane === "Browse";
    if (browseFirst) {
      const cancel = (await menu(page, "Query")).getByRole("menuitem", { name: /^Cancel/ });
      assert.equal(await cancel.getAttribute("aria-disabled"), "false");
      await cancel.click();
    } else {
      await queryTab.click();
      await page.getByRole("button", { name: "Cancel", exact: true }).click();
    }
    expected.push(["cancel_operation", browseFirst ? pageTarget : queryTarget]);
    assert.deepEqual(await calls(), expected, "one Cancel must target only the visible read");

    const finishCancelledRead = async (command) => {
      const pending = command === "browse_page" ? await expectPendingCancel(page, "Browse") : null;
      await page.evaluate((command) => {
        window.readReplies[command].reject("The operation was interrupted.");
      }, command);
      if (pending) await pending.waitFor({ state: "hidden" });
    };
    const interruption = page.getByRole("alert").filter({ hasText: "The operation was interrupted." });
    await finishCancelledRead(browseFirst ? "browse_page" : "start_query");
    await interruption.waitFor();
    assert.equal(await page.getByRole("grid").count(), 0);

    // Stay on the same tab. This separate command now targets the only busy pane.
    if (browseFirst) await (await paletteCommand(page, "Cancel")).click();
    else await page.keyboard.press("Control+.");
    expected.push(["cancel_operation", browseFirst ? queryTarget : pageTarget]);
    assert.deepEqual(await calls(), expected);

    await finishCancelledRead(browseFirst ? "start_query" : "browse_page");
    await (browseFirst ? queryTab : browseTab).click();
    await interruption.waitFor();
    assert.equal(await page.getByRole("grid").count(), 0);
    await settle(page);
    assert.deepEqual(await calls(), expected, "neither cancelled read may replay");
  });
}

for (const timing of ["between pulls", "during a pull"]) {
  test("Activity shows cancellation after Clear result when it settles " + timing, async (t) => {
    const page = await connectedPage(t);
    await page.evaluate((timing) => {
      const base = window.__TAURI_INTERNALS__.invoke;
      const history = [];
      const record = () => history.push({
        sql: "SELECT * FROM items", kind: "read", outcome: "cancelled", executed_at: 1,
      });
      window.__TAURI_INTERNALS__.invoke = async (command, args) => {
        if (command === "list_history") return [...history];
        if (command === "review_statement") window.reviewPreviewId = args.previewId;
        if (command === "start_query") window.previewId = args.previewId;
        if (command === "next_batch") {
          await new Promise((resolve, reject) => {
            window.rejectPull = () => {
              if (timing === "during a pull") record();
              reject(new Error("No remaining batch"));
            };
          });
        }
        if (command === "cancel_operation") {
          window.cancelId = args.previewId;
          await new Promise((resolve) => { window.finishCancel = resolve; });
          if (timing === "between pulls") record();
          return;
        }
        return base(command, args);
      };
    }, timing);
    await page.getByRole("button", { name: "Activity", exact: true }).click();
    const activity = page.getByRole("region", { name: "Activity" });
    await activity.getByText("No activity yet.").waitFor();
    const grid = await openGrid(page, "Query");
    await page.waitForFunction(() => typeof window.rejectPull === "function");
    await page.getByRole("button", { name: "Cancel", exact: true }).click();
    await page.waitForFunction(() => typeof window.finishCancel === "function");
    assert.ok(await page.evaluate(() =>
      Number.isSafeInteger(window.previewId) &&
      window.reviewPreviewId === window.previewId &&
      window.cancelId === window.previewId
    ));
    await (await menu(page, "Query")).getByRole("menuitem", { name: /^Clear result/ }).press("Enter");
    await grid.waitFor({ state: "hidden" });
    await page.evaluate(() => window.finishCancel());
    const entry = activity.getByRole("listitem").filter({ hasText: "SELECT * FROM items" });
    if (timing === "between pulls") {
      await entry.getByText("cancelled", { exact: true }).waitFor();
    } else {
      await settle(page);
      assert.equal(await entry.count(), 0);
    }
    await page.evaluate(() => window.rejectPull());
    await entry.getByText("cancelled", { exact: true }).waitFor();
    await settle(page);
    assert.equal(await grid.count(), 0);
    assert.equal(await activity.getByRole("listitem").count(), 1);
    assert.equal(await page.locator(".query-panel [role=alert]").count(), 0);
  });
}

test("Schema distinguishes all names hidden from an empty database across refreshes", async (t) => {
  const page = await connectedPage(t, false);
  await page.evaluate(() => {
    const base = window.__TAURI_INTERNALS__.invoke;
    let discovery = 0;
    window.__TAURI_INTERNALS__.invoke = async (command, args) => {
      if (command !== "discover") return base(command, args);
      if (++discovery === 2) throw new Error("Refresh unavailable");
      return { objects: [], truncated: discovery === 1 };
    };
  });

  await page.keyboard.press("Control+o");
  const schema = page.locator(".sidebar");
  const warning = schema.getByRole("status").filter({ hasText: "Some tables or views are hidden." });
  const empty = schema.getByText("No tables or views found.");
  await warning.waitFor();
  assert.match(await warning.innerText(), /10,000 names.*256 bytes/s);
  assert.equal(await empty.count(), 0);
  assert.equal(await schema.getByRole("treeitem").count(), 0);
  await (await menu(page, "Database")).getByText("Refresh metadata").click();
  await schema.getByRole("alert").waitFor();
  assert.ok(await warning.isVisible(), "keep the prior warning when refresh fails");
  await (await menu(page, "Database")).getByText("Refresh metadata").click();
  await empty.waitFor();
  assert.equal(await warning.count(), 0);
  assert.equal(await schema.getByRole("alert").count(), 0);
});

test("Schema and Browse disclose partial columns without hiding result data", async (t) => {
  const page = await connectedPage(t, false);
  await page.evaluate(() => {
    const base = window.__TAURI_INTERNALS__.invoke;
    const view = { name: "sqliteSales", kind: "view", columns: [] };
    const kept = { name: "amount", type_affinity: "" };
    const longName = "é".repeat(129);
    let partial = true;
    window.lookups = 0;
    window.__TAURI_INTERNALS__.invoke = async (command, args) => {
      if (command === "discover") {
        partial = window.lookups === 0;
        return { objects: [view], truncated: partial };
      }
      if (command === "describe_object") {
        window.lookups++;
        return { ...view, column_metadata_truncated: partial, columns: partial ? [] : [kept] };
      }
      if (command === "browse_page") {
        return {
          ...(await base(command, args)),
          object_name: view.name,
          columns: [partial ? longName : kept.name],
          rows: [[{ kind: "text", value: partial ? "original" : "refreshed" }]],
        };
      }
      return base(command, args);
    };
  });
  await page.keyboard.press("Control+o");
  const schema = page.locator(".sidebar");
  const view = schema.getByRole("treeitem").first();
  await view.waitFor();
  assert.equal(await page.evaluate(() => window.lookups), 0);
  await view.press("ArrowRight");
  const hidden = schema.getByRole("status").filter({ hasText: "Some columns or types are hidden." });
  await hidden.waitFor();
  assert.match(await hidden.innerText(), /1,024 columns.*256 bytes/s);
  assert.equal(await schema.getByRole("treeitem").count(), 1);
  assert.equal(await schema.getByRole("status").count(), 2);
  await page.keyboard.press("Enter");
  await page.getByRole("heading", { name: "Browse view: sqliteSales" }).waitFor();
  await page.getByRole("gridcell", { name: "original" }).waitFor();
  assert.equal(await page.evaluate(() => window.lookups), 1, "reuse the expanded description");
  const notice = page.getByRole("status").filter({ hasText: "Filter and sort may omit columns." });
  await notice.waitFor();
  const selectors = ["Filter column", "Sort column"].map((name) => page.getByRole("combobox", { name }));
  for (const control of selectors) {
    assert.equal(await control.getAttribute("aria-describedby"), await notice.getAttribute("id"));
    assert.deepEqual(await control.locator("option").allTextContents(), ["(none)"]);
  }

  await (await menu(page, "Database")).getByText("Refresh metadata").click();
  await hidden.waitFor({ state: "detached" });
  assert.equal(await schema.getByRole("status").count(), 0);
  await view.press("Enter");
  await page.getByRole("gridcell", { name: "refreshed" }).waitFor();
  assert.equal(await notice.count(), 0);
  assert.equal(await page.evaluate(() => window.lookups), 2);
  for (const control of selectors) {
    assert.equal(await control.getAttribute("aria-describedby"), null);
    assert.deepEqual(await control.locator("option").allTextContents(), ["(none)", "amount"]);
  }
});

test("Schema keeps keyboard focus distinct when either identifier contains a dot", async (t) => {
  const page = await connectedPage(t, false);
  await page.evaluate(() => {
    const base = window.__TAURI_INTERNALS__.invoke;
    window.__TAURI_INTERNALS__.invoke = async (command, args) => {
      if (command === "discover") {
        const objects = ["a", "a.b"].map((name) => ({ name, kind: "table", columns: [] }));
        return { objects, truncated: false };
      }
      if (command === "describe_object") {
        const column = { name: args.name === "a" ? "b.c" : "c", type_affinity: "TEXT" };
        return { name: args.name, kind: "table", columns: [column] };
      }
      return base(command, args);
    };
  });

  await page.keyboard.press("Control+o");
  const objects = page.locator(".objects > li");
  await objects.first().press("ArrowRight");
  await objects.first().locator(".colname").waitFor();
  await page.keyboard.press("End");
  await page.keyboard.press("ArrowRight");
  await objects.last().locator(".colname").waitFor();

  await page.keyboard.press("Home");
  await page.keyboard.press("ArrowRight");
  const current = page.locator('[role="treeitem"][tabindex="0"]');
  assert.equal(await current.count(), 1);
  assert.equal(await page.locator("[role=treeitem]:focus > .colname").textContent(), "b.c");
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("ArrowRight");
  assert.equal(await page.locator("[role=treeitem]:focus > .colname").textContent(), "c");
  await page.keyboard.press("ArrowLeft");
  assert.equal(await page.locator("[role=treeitem]:focus .objname").textContent(), "a.b");
});

test("Browse can replace a pending description before a page starts", async (t) => {
  const page = await connectedPage(t);
  await page.evaluate(() => {
    const base = window.__TAURI_INTERNALS__.invoke;
    window.browseCalls = [];
    window.__TAURI_INTERNALS__.invoke = async (cmd, args) => {
      if (cmd === "describe_object") {
        window.browseCalls.push([cmd, args.name]);
        if (args.name === "items") {
          await new Promise((resolve) => { window.releaseDescription = resolve; });
        }
        return { name: args.name, kind: "table", columns: [] };
      }
      if (cmd === "browse_page") {
        const name = args.request.object_name;
        window.browseCalls.push([cmd, name]);
        return {
          ...(await base(cmd, args)),
          object_name: name,
          columns: ["source"],
          rows: [[{ kind: "text", value: name }]],
        };
      }
      if (cmd === "cancel_operation") window.browseCalls.push([cmd, args]);
      return base(cmd, args);
    };
  });
  await page.getByRole("treeitem").first().press("Enter");
  await page.waitForFunction(() => typeof window.releaseDescription === "function");
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("Enter");
  const cell = page.getByRole("gridcell", { name: "other_table", exact: true });
  await cell.waitFor();
  await page.evaluate(() => window.releaseDescription());
  await settle(page);
  assert.ok(await cell.isVisible());
  assert.deepEqual(await page.evaluate(() => window.browseCalls), [
    ["describe_object", "items"], ["describe_object", "other_table"], ["browse_page", "other_table"],
  ]);
});

test("Scoped Cancel keeps the active Browse page when another table is requested", async (t) => {
  const page = await connectedPage(t);
  await page.evaluate(() => {
    const base = window.__TAURI_INTERNALS__.invoke;
    window.descriptions = [];
    window.browseIds = [];
    window.browseCancels = [];
    window.__TAURI_INTERNALS__.invoke = async (cmd, args) => {
      if (cmd === "describe_object") window.descriptions.push(args.name);
      if (cmd === "cancel_operation") {
        window.browseCancels.push(args);
        return new Promise((_, reject) => { window.failOldCancel = reject; });
      }
      if (cmd !== "browse_page") return base(cmd, args);
      window.browseIds.push(args.requestId);
      const name = args.request.object_name;
      await new Promise((resolve) => {
        if (name === "items") window.releaseOldPage = resolve;
        else window.releaseNewPage = resolve;
      });
      return {
        ...(await base(cmd, args)),
        object_name: name,
        columns: ["source"],
        rows: [[{ kind: "text", value: name }]],
      };
    };
  });
  await page.getByRole("treeitem").first().press("Enter");
  await page.waitForFunction(() => typeof window.releaseOldPage === "function");
  const [oldId] = await page.evaluate(() => window.browseIds);
  assert.ok(Number.isSafeInteger(oldId) && oldId > 0, "old page must carry a request ID");
  await page.getByRole("tab", { name: "Query", exact: true }).click();
  await page.getByRole("treeitem").first().press("ArrowDown");
  assert.equal(await page.locator('[role="treeitem"]:focus .objname').textContent(), "other_table");
  await page.keyboard.press("Enter");
  await settle(page);
  const calls = () => page.evaluate(() => [window.descriptions, window.browseIds, window.browseCancels]);
  assert.deepEqual(await calls(), [["items"], [oldId], []], "keep the active page and its Cancel target");
  const blocked = page.getByRole("status").filter({
    hasText: "Wait for the current page or cancel it before opening another object.",
  });
  await blocked.waitFor();
  await page.getByRole("heading", { name: "Browse table: items" }).waitFor();

  await page.keyboard.press("Control+.");
  await page.waitForFunction(() => typeof window.failOldCancel === "function");
  const pending = await expectPendingCancel(page, "Browse");
  const cancels = [{ sessionId: "fixture", requestId: oldId }];
  const other = page.getByRole("treeitem").filter({ hasText: "other_table" });
  await other.press("Enter");
  await settle(page);
  assert.ok(await pending.isVisible());
  assert.equal(await blocked.count(), 0);
  assert.deepEqual(await calls(), [["items"], [oldId], cancels]);
  await page.evaluate(() => window.releaseOldPage());
  await page.getByRole("gridcell", { name: "items", exact: true }).waitFor();
  await settle(page);
  assert.equal(await pending.count(), 0);
  assert.equal(await blocked.count(), 0);
  assert.deepEqual(await calls(), [["items"], [oldId], cancels], "a blocked open must never replay");

  await other.press("Enter");
  await page.waitForFunction(() => typeof window.releaseNewPage === "function");
  const [, newId] = await page.evaluate(() => window.browseIds);
  assert.ok(Number.isSafeInteger(newId) && newId > oldId, "replacement page must carry a fresh ID");
  await page.evaluate(() => window.failOldCancel("Obsolete Browse Cancel error."));
  await settle(page);
  assert.equal(await page.getByRole("alert").count(), 0);
  const run = (await menu(page, "Query")).getByRole("menuitem", { name: /^Run current/ });
  assert.equal(await run.getAttribute("aria-disabled"), "true");
  await page.evaluate(() => window.releaseNewPage());
  const cell = page.getByRole("gridcell", { name: "other_table", exact: true });
  await cell.waitFor();
  assert.equal(await run.getAttribute("aria-disabled"), "false");
  assert.deepEqual(await calls(), [["items", "other_table"], [oldId, newId], cancels]);
});

for (const timing of ["classification pending", "review visible"]) {
  test("switching databases discards the original write review · " + timing, async (t) => {
    const page = await connectedPage(t);
    const sql = "UPDATE items SET label = 'reviewed' WHERE id = 1";
    await page.evaluate(() => {
      const base = window.__TAURI_INTERNALS__.invoke;
      window.closedSessions = [];
      window.submittedWrites = [];
      window.__TAURI_INTERNALS__.invoke = async (command, args) => {
        switch (command) {
          case "connect_sqlite":
            await new Promise((resolve) => {
              window.finishPicker = resolve;
            });
            return {
              status: "connected",
              session: { session_id: "second", engine: "sqlite", read_only: true },
            };
          case "close_session":
            window.closedSessions.push(args.sessionId);
            return;
          case "review_statement":
            if (args.sessionId === "fixture") {
              await new Promise((resolve) => {
                window.finishFirstReview = resolve;
              });
            }
            return {
              class: "data_write",
              primary_verb: "UPDATE",
              multi_statement: false,
              destructive: false,
              review_id: "review-" + args.sessionId,
            };
          case "request_change_session":
            return { session_id: args.sessionId, engine: "sqlite", read_only: false };
          case "execute_mutation":
            window.submittedWrites.push(args);
            return { rows_affected: 1 };
          default:
            return base(command, args);
        }
      };
    });
    const editor = page.locator("textarea.sql");
    const dialog = page.getByRole("dialog");
    await editor.fill(sql);
    await openGrid(page, "Browse");
    await page.keyboard.press("Control+Enter");
    await page.waitForFunction(() => typeof window.finishFirstReview === "function");
    await editor.waitFor({ state: "visible" });
    await page.keyboard.press("Control+o");
    await page.waitForFunction(() => typeof window.finishPicker === "function");
    if (timing === "review visible") {
      await page.evaluate(() => window.finishFirstReview());
      await dialog.waitFor();
    }

    await page.evaluate(() => window.finishPicker());
    await page.waitForFunction(() => window.closedSessions.length === 1);
    if (timing === "classification pending") {
      await page.evaluate(() => window.finishFirstReview());
    }
    await settle(page);
    assert.deepEqual(await page.evaluate(() => window.closedSessions), ["fixture"]);
    assert.equal(await dialog.count(), 0);
    assert.deepEqual(await page.evaluate(() => window.submittedWrites), []);
    assert.equal(await editor.inputValue(), sql);

    // The preserved draft needs a new review and approval on the replacement.
    const browseGrid = await openGrid(page, "Browse");
    await browseGrid.getByRole("gridcell").first().focus();
    await page.keyboard.press("Control+Enter");
    await dialog.waitFor();
    await page.keyboard.press("Escape");
    await dialog.waitFor({ state: "hidden" });
    assert.ok(
      await editor.evaluate((input) => document.activeElement === input),
      "dismissing a review opened from a Browse cell returns focus to the SQL editor",
    );
    await page.keyboard.press("Control+Enter");
    await dialog.getByRole("button", { name: /Enable write mode/ }).click();
    await dialog.getByRole("button", { name: "Confirm", exact: true }).click();
    await page.getByText("Statement applied — rows affected: 1.").waitFor();
    const submitted = await page.evaluate(() => window.submittedWrites);
    const requestId = submitted[0]?.requestId;
    assert.ok(Number.isSafeInteger(requestId) && requestId > 0);
    assert.deepEqual(submitted, [
      { sessionId: "second", sql, confirmedSql: sql, typedWord: null, reviewId: "review-second", requestId },
    ]);
  });
}

// Give scroll events, resize observers and the frame-coalesced render time to settle.
async function settle(page) {
  await page.evaluate(
    () =>
      new Promise((resolve) =>
        requestAnimationFrame(() => requestAnimationFrame(() => requestAnimationFrame(resolve))),
      ),
  );
}

async function reachableRow(page, grid) {
  const pane = page.locator(".workspace-pane:not([hidden])");
  const scroller = grid.locator("..");
  assert.ok(await scroller.evaluate((el) => el.clientHeight >= 64), "room for header and data");
  // Each size starts above the results, even if the previous size scrolled the pane.
  await pane.evaluate((el) => el.scrollTo(0, 0));
  await scroller.evaluate((el) => el.scrollTo(0, 0));
  await settle(page);
  const box = await pane.boundingBox();
  await page.mouse.move(box.x + 5, box.y + 10);
  await page.mouse.wheel(0, 700);
  await page.waitForFunction(
    (workspace) => {
      const cell = workspace.querySelector('[role="gridcell"]');
      if (!cell || workspace.scrollTop === 0) return false;
      const r = cell.getBoundingClientRect();
      return document.elementFromPoint(r.left + 5, r.top + r.height / 2) === cell;
    },
    await pane.elementHandle(),
  );
}

for (const pane of ["Query", "Browse"]) {
  test(pane + " grid remains reachable in a short pane", async (t) => {
    const page = await connectedPage(t);
    const grid = await openGrid(page, pane);
    if (pane === "Query") {
      const editor = page.locator("textarea.sql");
      await editor.evaluate((el) => {
        el.style.height = "550px";
      });
      await reachableRow(page, grid);
      await editor.evaluate((el) => {
        el.style.height = "";
      });
    }
    await page.setViewportSize({ width: 512, height: 350 });
    await reachableRow(page, grid);
    await grid.getByRole("columnheader").first().focus();
    for (const key of ["ArrowDown", "PageDown"]) {
      await page.keyboard.press(key);
      await settle(page);
      assert.ok(
        await page.evaluate(() => {
          const cell = document.activeElement;
          const r = cell.getBoundingClientRect();
          return (
            cell.getAttribute("role") === "gridcell" &&
            document.elementFromPoint(r.left + 5, r.top + r.height / 2) === cell
          );
        }),
        "the focused row stays visible in the short workspace",
      );
    }
  });

  test(pane + " grid covers a tall viewport while keeping the DOM bounded", async (t) => {
    const page = await connectedPage(t);
    const grid = await openGrid(page, pane);
    const scroller = grid.locator("..");
    await page.setViewportSize({ width: 1536, height: 2100 });
    for (const offset of [0, 320, 640]) {
      await scroller.evaluate((el, y) => el.scrollTo(y === 0 ? 0 : el.scrollWidth, y), offset);
      await settle(page);
      const view = await scroller.evaluate((el) => {
        const r = el.getBoundingClientRect();
        const sample = document.elementFromPoint(r.right - 28, r.bottom - 28);
        const walker = document.createTreeWalker(el, NodeFilter.SHOW_ALL);
        let nodes = 1;
        while (walker.nextNode()) nodes++;
        return {
          height: el.clientHeight,
          hit: sample?.getAttribute("role"),
          nodes,
          lastColumn: el
            .querySelector("tbody tr[aria-rowindex] td[role=gridcell]:last-of-type")
            ?.getAttribute("aria-colindex"),
        };
      });
      assert.ok(view.height > 1500, "use the available height");
      assert.equal(view.hit, "gridcell", "visible data should fill the viewport after scrolling");
      assert.ok(view.nodes <= 3000, "live grid DOM nodes: " + view.nodes);
      if (offset > 0) assert.equal(view.lastColumn, "90", "last column is reachable");
    }
  });
}

test("Unicode previews, hover, Inspect, copy and keyboard focus", async (t) => {
  const page = await connectedPage(t);
  const editor = page.locator("textarea.sql");
  await editor.focus();
  await page.keyboard.press("Tab");
  await page.keyboard.press("Shift+Tab");
  const ring = () =>
    page.evaluate(() => {
      const style = getComputedStyle(document.activeElement);
      return [style.outlineWidth, style.outlineStyle];
    });
  assert.deepEqual(await ring(), ["2px", "solid"]);
  await page.emulateMedia({ forcedColors: "active" });
  assert.deepEqual(await ring(), ["2px", "solid"]);
  await page.locator(".skip-link").focus();
  await page.keyboard.press("Enter");
  assert.equal(await page.evaluate(() => document.activeElement.id), "main-content");
  assert.deepEqual(await ring(), ["2px", "solid"]);
  await page.emulateMedia({ forcedColors: "none" });
  assert.deepEqual(await ring(), ["2px", "solid"]);
  await page.getByRole("treeitem").first().focus();
  await page.keyboard.press("F6");
  assert.equal(await page.evaluate(() => document.activeElement.textContent.trim()), "Disconnect");
  const grid = await openGrid(page, "Query");
  const cell = grid.getByRole("gridcell").first();
  assert.equal(await cell.textContent(), "x".repeat(159) + "😀…");
  const height = (await cell.boundingBox()).height;
  assert.equal(height, 32, "supplementary characters fit the virtual row height");
  await cell.hover();
  assert.equal((await cell.boundingBox()).height, height);
  await cell.click({ button: "right" });
  await page.getByRole("menuitem", { name: /Inspect value/i }).click();
  const dialog = page.getByRole("dialog", { name: /Inspect value.*column_0.*row 1/ });
  assert.equal(await dialog.locator("textarea").first().inputValue(), firstValue);
  await dialog.getByRole("button", { name: "Copy display value" }).click();
  assert.equal(await page.evaluate(() => window.copied), firstValue);
});

const exportScope = JSON.parse(readFileSync("src-tauri/tests/data/sqlite-export.json", "utf8"));

test("Export uses the edited Query SQL and format with a focused cell in a limited preview", async (t) => {
  assert.equal(exportScope.source, "query_editor");
  assert.equal(exportScope.selection, false);
  assert.equal(exportScope.preview_limited, false);
  const page = await connectedPage(t);
  await mockThousandRowPreview(page, 1);
  await page.evaluate(() => {
    const base = window.__TAURI_INTERNALS__.invoke;
    window.exportsStarted = [];
    window.__TAURI_INTERNALS__.invoke = async (command, args) => {
      if (command !== "export_query") return base(command, args);
      window.exportsStarted.push(args);
      return {
        status: "completed",
        summary: {
          rows_written: 1001, bytes_written: args.format === "Csv" ? 4896 : 69964,
          format: args.format, truncated: false,
        },
      };
    };
  });

  const editor = page.getByRole("textbox", { name: "SQL editor" });
  await editor.fill("SELECT id FROM items ORDER BY id");
  const grid = await openGrid(page, "Query");
  const limited = page.getByRole("status").filter({ hasText: "Showing the first 1000 rows. More rows exist." });
  await limited.waitFor();
  const format = page.getByRole("combobox", { name: "Export format" });
  for (const [type, sql, bytes, cell] of [
    ["Csv", "SELECT id FROM items ORDER BY id DESC", 4896, "7"],
    ["Ndjson", "SELECT id + 1 FROM items ORDER BY id", 69964, "2"],
  ]) {
    await editor.fill(sql);
    await format.selectOption(type);
    const target = grid.getByRole("gridcell", { name: cell, exact: true });
    if (type === "Csv") {
      await target.press("Shift+F10");
      await page.getByRole("menuitem", { name: /^Export query SQL/ }).click();
    } else {
      await target.press("Control+Shift+e");
    }
    await page.getByRole("status").filter({ hasText: `Exported 1001 rows (${bytes} bytes).` }).waitFor();
    const { requestId, ...args } = await page.evaluate(() => window.exportsStarted.at(-1));
    assert.ok(Number.isSafeInteger(requestId) && requestId > 0);
    assert.deepEqual(args, { sessionId: "fixture", sql, format: type });
  }
  assert.equal(await page.evaluate(() => window.exportsStarted.length), 2);
  assert.equal(await page.evaluate(() => window.starts), 1);
  assert.ok(await limited.isVisible());
  assert.equal(await grid.getAttribute("aria-rowcount"), "1001");
});

test("Filtered Browse blocks grid export and its shortcut without exporting the hidden Query", async (t) => {
  assert.equal(exportScope.browse_page, false);
  assert.equal(exportScope.browse_filter, false);
  const page = await connectedPage(t);
  await page.evaluate(() => {
    const base = window.__TAURI_INTERNALS__.invoke;
    window.exportsStarted = [];
    window.__TAURI_INTERNALS__.invoke = async (command, args) => {
      if (command === "export_query") window.exportsStarted.push(args);
      if (command === "describe_object") {
        return { name: "items", kind: "table", columns: [{ name: "name", type_affinity: "TEXT" }] };
      }
      if (command !== "browse_page") return base(command, args);
      const value = args.request.filter_column === "name" ? args.request.filter_value : "unfiltered";
      return {
        ...(await base(command, args)), columns: ["name"],
        rows: [[{ kind: "text", value }]],
      };
    };
  });
  const editor = page.getByRole("textbox", { name: "SQL editor" });
  const sql = "SELECT 42";
  await editor.fill(sql);
  const grid = await openGrid(page, "Browse");
  await page.getByRole("combobox", { name: "Filter column" }).selectOption("name");
  await page.getByRole("textbox", { name: "Filter value" }).fill("filtered");
  await page.getByRole("button", { name: "Apply", exact: true }).click();
  const cell = grid.getByRole("gridcell", { name: "filtered", exact: true });
  await cell.press("Shift+F10");
  const item = page.getByRole("menuitem", { name: /^Export query SQL/ });
  assert.equal(await item.getAttribute("aria-disabled"), "true");
  const reason = "Export from Browse is not available.";
  assert.equal(await item.locator(".reason").textContent(), reason);
  await item.press("Enter");
  await page.keyboard.press("Escape");
  await cell.press("Control+Shift+e");
  await page.getByRole("status").filter({ hasText: reason }).waitFor();
  assert.deepEqual(await page.evaluate(() => window.exportsStarted), []);

  await page.getByRole("tab", { name: "Query", exact: true }).click();
  assert.equal(await editor.inputValue(), sql);
  await page.getByRole("button", { name: "Export query SQL", exact: true }).click();
  await page.getByRole("status").filter({ hasText: "Export cancelled." }).waitFor();
  const calls = await page.evaluate(() => window.exportsStarted);
  assert.equal(calls.length, 1);
  assert.equal(calls[0].sql, sql);
});

test("Settings and Activity share saved history while the restored draft stays untouched", async (t) => {
  const page = await connectedPage(t);
  const editor = page.locator("textarea.sql");
  const original = await editor.inputValue();
  const notice = page.getByText("Draft restored. It has not been run.", { exact: true });
  await notice.waitFor();
  await page.evaluate(() => {
    const base = window.__TAURI_INTERNALS__.invoke;
    let cleared = false;
    window.workspaceCalls = [];
    window.__TAURI_INTERNALS__.invoke = async (command, args) => {
      if (command === "list_history") {
        if (args.limit !== 100) throw new Error("unexpected history limit");
        if (cleared) return [];
        return Array.from({ length: 100 }, (_, i) => ({
          sql: "SELECT " + (101 - i), kind: "read", outcome: "succeeded", executed_at: 1,
        }));
      }
      if (["save_draft", "start_query", "review_statement", "clear_history"].includes(command)) {
        window.workspaceCalls.push(command);
      }
      if (command === "clear_history") {
        cleared = true;
        return;
      }
      return base(command, args);
    };
  });

  await page.locator(".activity-toggle").click();
  const panel = page.getByRole("region", { name: "Activity" });
  await panel.getByText("SELECT 101", { exact: true }).waitFor();
  const rows = panel.locator(".sql");
  assert.deepEqual(await rows.allTextContents(), Array.from({ length: 100 }, (_, i) => "SELECT " + (101 - i)));
  await page.keyboard.press("Control+k");
  const search = page.getByRole("combobox", { name: /Search commands/ });
  await search.fill("Settings");
  await search.press("Enter");
  const dialog = page.getByRole("dialog", { name: "Settings" });
  await dialog.getByText("Entries kept locally: 100.").waitFor();
  await dialog.getByText(/One draft is shared across databases/).waitFor();
  await dialog.getByText(/Close and macOS Quit try to save edits first/).waitFor();
  await dialog.getByText(/Clearing Activity keeps your draft/).waitFor();
  const clear = dialog.getByRole("button", { name: "Clear all activity…" });
  await clear.click();
  await dialog.getByRole("button", { name: "Cancel" }).click();
  assert.deepEqual(await page.evaluate(() => window.workspaceCalls), []);
  await clear.click();
  await dialog.getByRole("button", { name: "Clear", exact: true }).click();
  await dialog.getByText("Entries kept locally: 0.").waitFor();
  await dialog.getByRole("button", { name: "Close" }).click();
  await panel.getByText("No activity yet.").waitFor();
  assert.equal(await editor.inputValue(), original);
  assert.ok(await notice.isVisible());
  assert.equal(await page.evaluate(() => window.starts), 0);
  assert.deepEqual(await page.evaluate(() => window.workspaceCalls), ["clear_history"]);
});

test("restored-draft notice follows editing and export outcomes", async (t) => {
  const page = await connectedPage(t);
  const notice = page.getByText("Draft restored. It has not been run.", { exact: true });
  const button = page.getByRole("button", { name: "Export query SQL", exact: true });
  await notice.waitFor();
  assert.equal(await page.evaluate(() => window.starts), 0);
  await button.click();
  const expectExport = async (message) => {
    const visible = page.getByRole("tabpanel", { name: "Query" });
    await visible.getByText(message, { exact: true }).waitFor();
    assert.equal(await page.getByRole("status").filter({ hasText: message }).count(), 1);
  };
  await expectExport("Export cancelled.");
  assert.ok(await notice.isVisible());
  await page.evaluate(() => {
    window.exportStatus = "completed";
  });
  await button.click();
  await expectExport("Exported 1 row (13 bytes).");
  await notice.waitFor({ state: "hidden" });
  await page.reload();
  await page.keyboard.press("Control+o");
  await notice.waitFor();
  await page.locator("textarea.sql").fill("");
  await notice.waitFor({ state: "hidden" });
});

for (const [format, bytes] of [["Csv", 4], ["Ndjson", 31]]) {
  test(`${format.toUpperCase()} write failure clears prior success and waits for an explicit retry`, async (t) => {
    const page = await connectedPage(t);
    const sql = "SELECT 'ok'";
    const failure = "export write failed [export_io]";
    await page.evaluate(({ bytes, failure }) => {
      const base = window.__TAURI_INTERNALS__.invoke;
      window.exportsStarted = [];
      window.__TAURI_INTERNALS__.invoke = async (command, args) => {
        if (command !== "export_query") return base(command, args);
        window.exportsStarted.push(args);
        if (window.exportsStarted.length === 2) return Promise.reject(failure);
        return {
          status: "completed",
          summary: { rows_written: 1, bytes_written: bytes, format: args.format, truncated: false },
        };
      };
    }, { bytes, failure });

    const pane = page.getByRole("tabpanel", { name: "Query" });
    const button = pane.getByRole("button", { name: "Export query SQL", exact: true });
    const alert = pane.getByRole("alert");
    const success = `Exported 1 row (${bytes} bytes).`;
    const expectSuccess = async () => {
      await pane.getByText(success, { exact: true }).waitFor();
      await page.getByRole("status").filter({ hasText: success }).waitFor();
      assert.equal(await alert.count(), 0);
    };
    await pane.getByRole("textbox", { name: "SQL editor" }).fill(sql);
    await pane.getByRole("combobox", { name: "Export format" }).selectOption(format);
    await button.click();
    await expectSuccess();

    await button.click();
    await alert.waitFor();
    await settle(page);
    assert.equal(await alert.textContent(), failure);
    assert.equal(await pane.locator(".export-msg").count(), 0);
    assert.equal(await page.getByRole("status").filter({ hasText: /Export/i }).count(), 0);
    assert.ok(await button.isEnabled());
    assert.equal(await page.evaluate(() => window.exportsStarted.length), 2);

    await button.click();
    await expectSuccess();
    const calls = await page.evaluate(() => window.exportsStarted);
    assert.equal(calls.length, 3);
    let previousId = 0;
    for (const { requestId, ...args } of calls) {
      assert.deepEqual(args, { sessionId: "fixture", sql, format });
      assert.ok(Number.isSafeInteger(requestId) && requestId > previousId);
      previousId = requestId;
    }
    assert.equal(await page.evaluate(() => window.starts), 0);
  });
}

test("a delayed export stays pending until streaming stops and retries only on request", async (t) => {
  const page = await connectedPage(t);
  await openGrid(page, "Browse");
  const query = page.getByRole("tab", { name: "Query", exact: true });
  await query.click();
  await page.evaluate(() => {
    const base = window.__TAURI_INTERNALS__.invoke;
    window.exportsStarted = [];
    window.__TAURI_INTERNALS__.invoke = async (command, args) => {
      if (command === "cancel_operation") {
        await new Promise((resolve) => { window.acknowledgeCancel = resolve; });
        return;
      }
      if (command !== "export_query") return base(command, args);
      window.exportsStarted.push(args.requestId);
      if (window.exportsStarted.length === 1) {
        return new Promise((_, reject) => { window.interruptExport = reject; });
      }
      // Only a summary crosses IPC, even for a million-row export.
      return {
        status: "completed",
        summary: { rows_written: 1_000_000, bytes_written: 13_000_000, format: "csv", truncated: false },
      };
    };
  });

  const button = page.getByRole("button", { name: "Export query SQL", exact: true });
  await button.click();
  await page.waitForFunction(() => typeof window.interruptExport === "function");
  await page.getByRole("button", { name: "Cancel", exact: true }).click();
  const pending = await expectPendingCancel(page, "Export");
  await page.waitForFunction(() => typeof window.acknowledgeCancel === "function");
  await page.evaluate(() => window.acknowledgeCancel());
  await page.getByRole("tab", { name: "Browse", exact: true }).click();
  assert.ok(await pending.isVisible(), "Cancel acknowledgement must keep the export pending");
  await query.click();
  assert.ok(await button.isDisabled());
  assert.equal(await page.getByRole("alert").count(), 0);
  assert.equal(await page.getByText("Export cancelled.", { exact: true }).count(), 0);

  // Interrupted streaming rejects the original command, unlike a dismissed save dialog.
  await page.evaluate(() => window.interruptExport("export cancelled"));
  await page.getByRole("alert").filter({ hasText: "export cancelled" }).waitFor();
  assert.equal(await pending.count(), 0);
  assert.ok(await button.isEnabled());
  await settle(page);
  assert.equal(await page.evaluate(() => window.exportsStarted.length), 1);

  await button.click();
  await page.getByRole("status").filter({ hasText: "Exported 1000000 rows (13000000 bytes)." }).waitFor();
  assert.equal(await page.getByRole("alert").count(), 0);
  const ids = await page.evaluate(() => window.exportsStarted);
  assert.equal(ids.length, 2);
  assert.ok(ids[1] > ids[0]);
  assert.equal(await page.evaluate(() => window.starts), 0);
});

test("a reviewed write allows Cancel retry and reports only the native outcome", async (t) => {
  const page = await connectedPage(t);
  await page.evaluate(() => {
    const base = window.__TAURI_INTERNALS__.invoke;
    let reviews = 0;
    window.writes = [];
    window.cancels = [];
    window.historyLoads = 0;
    window.__TAURI_INTERNALS__.invoke = async (command, args) => {
      switch (command) {
        case "list_history":
          window.historyLoads++;
          return [];
        case "request_change_session":
          return { session_id: args.sessionId, engine: "sqlite", read_only: false };
        case "review_statement":
          return {
            class: "data_write", primary_verb: "UPDATE", multi_statement: false,
            destructive: false, review_id: "review-" + ++reviews,
          };
        case "execute_mutation":
          window.writes.push(args.requestId);
          return new Promise((resolve, reject) => {
            window.interruptWrite = () => reject(new Error("operation cancelled before SQLite execution"));
            window.commitWrite = () => resolve({ rows_affected: 1 });
          });
        case "cancel_operation":
          window.cancels.push(args);
          if (window.cancels.length !== 2) throw new Error("Could not request cancellation.");
          return;
      }
      return base(command, args);
    };
  });

  await page.getByRole("button", { name: "read-only", exact: true }).click();
  await page.getByRole("button", { name: "read-write", exact: true }).waitFor();
  await page.getByRole("button", { name: "Activity", exact: true }).click();
  await page.getByText("No activity yet.").waitFor();
  const editor = page.getByRole("textbox", { name: "SQL editor" });
  const alert = page.locator(".query-panel [role=alert]");
  const cancel = page.getByRole("button", { name: "Cancel", exact: true });
  const applied = page.getByRole("status").filter({ hasText: "Statement applied" });
  await editor.fill("UPDATE items SET label = 'reviewed' WHERE id = 1");
  const startAndFailCancel = async (count) => {
    await editor.press("Control+Enter");
    await page.getByRole("dialog").getByRole("button", { name: "Confirm" }).click();
    await page.waitForFunction((n) => window.writes.length === n, count);
    assert.ok(await editor.evaluate((el) => el === document.activeElement));
    await page.keyboard.press("Control+.");
    await alert.filter({ hasText: "Could not request cancellation." }).waitFor();
    assert.equal(await page.getByText("Write cancellation requested.").count(), 0);
    assert.ok(await cancel.isEnabled());
  };

  await startAndFailCancel(1);
  await page.keyboard.press("Control+.");
  const pending = await expectPendingCancel(page, "Write");
  await settle(page);
  assert.equal(await alert.count(), 0);
  assert.equal(await applied.count(), 0);
  assert.ok(await editor.evaluate((el) => el === document.activeElement));
  assert.ok(await page.getByRole("button", { name: "Running…" }).isDisabled());
  assert.equal(await page.evaluate(() => window.historyLoads), 1, "Cancel alone is not a terminal result");
  await page.evaluate(() => window.interruptWrite());
  await alert.filter({ hasText: "cancelled before SQLite execution" }).waitFor();
  assert.equal(await pending.count(), 0);
  assert.equal(await applied.count(), 0);
  await page.waitForFunction(() => window.historyLoads === 2);
  assert.equal(await page.evaluate(() => window.writes.length), 1);

  await startAndFailCancel(2);
  await page.evaluate(() => window.commitWrite());
  await applied.filter({ hasText: "rows affected: 1." }).waitFor();
  assert.equal(await alert.count(), 0);
  assert.ok(await editor.evaluate((el) => el === document.activeElement));
  await page.waitForFunction(() => window.historyLoads === 3);
  const { writes, cancels } = await page.evaluate(() => ({ writes: window.writes, cancels: window.cancels }));
  assert.equal(writes.length, 2);
  assert.ok(writes[1] > writes[0]);
  assert.deepEqual(cancels, [writes[0], writes[0], writes[1]].map((requestId) => ({ sessionId: "fixture", requestId })));
});

test("Scoped Cancel preserves Browse, export and reviewed write request identity", async (t) => {
  const page = await connectedPage(t);
  const readSql = "SELECT * FROM items";
  const writeSql = "UPDATE items SET label = 'reviewed' WHERE id = 1";
  await page.evaluate((writeSql) => {
    const base = window.__TAURI_INTERNALS__.invoke;
    let reviews = 0;
    window.workflowCalls = [];
    window.finishWorkflow = [];
    window.failWorkflowCancel = [];
    window.__TAURI_INTERNALS__.invoke = async (command, args) => {
      switch (command) {
        case "browse_page":
          window.workflowCalls.push([command, args]);
          break;
        case "export_query":
        case "execute_mutation":
          window.workflowCalls.push([command, args]);
          return new Promise((resolve) => { window.finishWorkflow.push(resolve); });
        case "cancel_operation":
          window.workflowCalls.push([command, args]);
          return new Promise((_, reject) => { window.failWorkflowCancel.push(reject); });
        case "request_change_session":
          return { session_id: args.sessionId, engine: "sqlite", read_only: false };
        case "review_statement":
          if (args.sql === writeSql) {
            return {
              class: "data_write", primary_verb: "UPDATE", multi_statement: false,
              destructive: false, review_id: "review-" + ++reviews,
            };
          }
          break;
      }
      return base(command, args);
    };
  }, writeSql);

  await page.getByRole("button", { name: "read-only", exact: true }).click();
  await page.getByRole("button", { name: "read-write", exact: true }).waitFor();
  const editor = page.getByRole("textbox", { name: "SQL editor" });
  await editor.fill(readSql);
  await openGrid(page, "Query");
  await page.getByRole("status").filter({ hasText: "Query complete. 240 rows returned." }).waitFor();
  await openGrid(page, "Browse");
  const calls = () => page.evaluate(() => window.workflowCalls);
  const [[browseCommand, browseArgs]] = await calls();
  assert.equal(browseCommand, "browse_page");
  assert.equal(browseArgs.sessionId, "fixture");
  assert.equal(browseArgs.request.object_name, "items");
  let previousId = browseArgs.requestId;
  assert.ok(Number.isSafeInteger(previousId) && previousId > 0, "Browse must carry a request ID");
  const expected = [[browseCommand, browseArgs]];
  await page.getByRole("tab", { name: "Query", exact: true }).click();
  const oldCell = page.getByRole("gridcell", { name: "1,1", exact: true });
  await oldCell.waitFor();

  const exportButton = page.getByRole("button", { name: "Export query SQL", exact: true });
  const review = page.getByRole("dialog", { name: "Review native statement" });
  const run = page.getByRole("button", { name: "Run", exact: true });
  const cancel = page.getByRole("button", { name: "Cancel", exact: true });
  const queryPane = page.getByRole("tabpanel", { name: "Query" });
  let started = 0;
  let cancelled = 0;
  for (const command of ["export_query", "execute_mutation"]) {
    for (const attempt of [1, 2]) {
      const isExport = command === "export_query";
      if (isExport) {
        await editor.fill(readSql);
        await exportButton.click();
      } else {
        await editor.fill(writeSql);
        await run.click();
        await review.waitFor();
        await review.getByRole("button", { name: "Confirm", exact: true }).click();
      }
      await page.waitForFunction((count) => window.finishWorkflow.length === count, ++started);
      const [, { requestId }] = (await calls()).at(-1);
      assert.ok(Number.isSafeInteger(requestId) && requestId > previousId, command + " must carry a fresh ID");
      previousId = requestId;
      expected.push([command, isExport
        ? { sessionId: "fixture", sql: readSql, format: "Csv", requestId }
        : { sessionId: "fixture", sql: writeSql, confirmedSql: writeSql, typedWord: null,
          reviewId: "review-" + attempt, requestId }]);
      assert.deepEqual(await calls(), expected);

      if (attempt === 1) {
        await cancel.click();
        await page.waitForFunction((count) => window.failWorkflowCancel.length === count, ++cancelled);
        const pending = await expectPendingCancel(page, isExport ? "Export" : "Write");
        if (!isExport) {
          await page.getByRole("tab", { name: "Browse", exact: true }).click();
          assert.ok(await pending.isVisible(), "a background write keeps its pending status");
          await page.getByRole("tab", { name: "Query", exact: true }).click();
        }
        expected.push(["cancel_operation", { sessionId: "fixture", requestId }]);
        assert.deepEqual(await calls(), expected);
      } else {
        await page.evaluate((index) => window.failWorkflowCancel[index]("Obsolete Cancel error."), cancelled - 1);
        await settle(page);
        assert.equal(await queryPane.getByRole("alert").count(), 0);
        assert.ok(await cancel.isEnabled(), "the retry remains active after the old Cancel error");
      }

      // Cancel can lose to completion. The native outcome determines what the UI reports.
      const outcome = isExport
        ? { status: "completed", summary: { rows_written: attempt, bytes_written: 13 * attempt } }
        : { rows_affected: attempt };
      await page.evaluate(([i, outcome]) => window.finishWorkflow[i](outcome), [started - 1, outcome]);
      await queryPane.getByText(isExport
        ? (attempt === 1 ? "Exported 1 row (13 bytes)." : "Exported 2 rows (26 bytes).")
        : "Statement applied — rows affected: " + attempt + ".", { exact: true }).waitFor();
      assert.equal(await page.getByRole("status").filter({ hasText: "cancellation requested." }).count(), 0);
      assert.ok(await oldCell.isVisible(), "the existing Query result stays visible");
      assert.ok(await run.isEnabled());
      assert.equal(await queryPane.getByRole("alert").count(), 0);
    }
  }
  await settle(page);
  assert.deepEqual(await calls(), expected, "completed or cancelled work must never replay");
  assert.equal(await page.evaluate(() => window.starts), 1, "the preview must never replay");
});

test("scroll bursts render the final position and keyboard paging retains focus", async (t) => {
  const page = await connectedPage(t);
  const grid = await openGrid(page, "Query");
  const scroller = grid.locator("..");
  await settle(page);
  const frames = await scroller.evaluate((el) => {
    const schedule = window.requestAnimationFrame;
    let count = 0;
    window.requestAnimationFrame = (callback) => {
      count++;
      return schedule.call(window, callback);
    };
    try {
      for (const offset of [320, 640]) {
        el.scrollTop = offset;
        el.dispatchEvent(new Event("scroll"));
      }
    } finally {
      window.requestAnimationFrame = schedule;
    }
    return count;
  });
  assert.equal(frames, 1);
  await settle(page);
  const mounted = await grid
    .locator("tbody tr[aria-rowindex]")
    .evaluateAll((rows) => rows.map((row) => Number(row.getAttribute("aria-rowindex"))));
  assert.ok(mounted[0] > 2 && mounted.includes(22), "render the window around final scrollTop 640");
  await scroller.evaluate((el) => el.scrollTo(0, 0));
  await settle(page);
  await grid.getByRole("columnheader").first().focus();
  await page.keyboard.press("ArrowDown");
  await settle(page);
  const focusedRow = () =>
    page.evaluate(() =>
      Number(document.activeElement.closest("tr")?.getAttribute("aria-rowindex")),
    );
  assert.equal(await focusedRow(), 2);
  await page.keyboard.press("PageDown");
  await settle(page);
  assert.ok((await focusedRow()) > 2, "PageDown keeps focus in a later result row");
  for (const modifier of ["Control", "Meta"]) {
    await page.keyboard.press(modifier + "+Home");
    await settle(page);
    await page.keyboard.press(modifier + "+End");
    await settle(page);
    assert.equal(await focusedRow(), 241, "focus follows the last row as it mounts");
    assert.equal(
      await page.evaluate(() => document.activeElement.getAttribute("aria-colindex")),
      "90",
    );
  }
});

test("Ctrl+Home reaches the first cell after tabbing back into each scrolled grid", async (t) => {
  const page = await connectedPage(t);
  await openGrid(page, "Query");
  await page.getByRole("grid", { name: "Query results, 240 rows" }).waitFor();
  await openGrid(page, "Browse");
  await populateActivity(page);

  const enterGrid = async (name) => {
    const selectedTab = page.getByRole("tab", { selected: true });
    await selectedTab.press(name === "Query" ? "Home" : "End");
    const tab = page.getByRole("tab", { name });
    assert.ok(await tab.evaluate((el) => el === document.activeElement));

    const pane = page.getByRole("tabpanel", { name });
    const focusedStop = pane.locator('[role="grid"] [tabindex="0"]:focus');
    for (let i = 0; i < 10 && (await focusedStop.count()) === 0; i++) {
      await page.keyboard.press("Tab");
    }
    assert.equal(await focusedStop.count(), 1, `Tab enters the ${name} grid`);
    return pane;
  };

  const assertFocusedCell = async (pane, value) => {
    await settle(page);
    const cell = pane.locator('[role="gridcell"]:focus');
    assert.equal(await cell.count(), 1, "focus is on a data cell in the active pane");
    assert.equal(await cell.textContent(), value);
    assert.ok(
      await cell.evaluate((el) => {
        const box = el.getBoundingClientRect();
        return document.elementFromPoint(box.left + box.width / 2, box.top + box.height / 2) === el;
      }),
      "the focused cell is visible",
    );
  };

  const workspaces = [
    ["Query", "239,89"],
    ["Browse", "99,89"],
  ];
  for (const [name, last] of workspaces) {
    const pane = await enterGrid(name);
    await page.keyboard.press("Control+End");
    await assertFocusedCell(pane, last);
  }
  for (const [name, last] of workspaces) {
    const pane = await enterGrid(name);
    await assertFocusedCell(pane, last);
    await page.keyboard.press("Control+Home");
    await assertFocusedCell(pane, "x".repeat(159) + "😀…");
  }
});

async function menu(page, name) {
  await page.getByRole("menubar").getByRole("menuitem", { name, exact: true }).click();
  return page.getByRole("menu");
}

async function paletteCommand(page, label) {
  await page.keyboard.press("Control+k");
  await page.getByRole("combobox", { name: /Search commands/ }).fill(label);
  return page.getByRole("option", { name: new RegExp("^" + label) });
}

test("a damaged Browse page clears stale rows and reopening waits for an explicit read", async (t) => {
  const page = await connectedPage(t);
  const failure = "SQLite detected corruption. Check the database against a backup. [sqlite.corrupt]";
  await page.evaluate((message) => {
    const base = window.__TAURI_INTERNALS__.invoke;
    window.pageRequests = [];
    let opens = 0;
    window.__TAURI_INTERNALS__.invoke = async (command, args) => {
      if (command === "connect_sqlite") {
        if (++opens === 1) throw new Error("sqlite open failed: " + message);
        const result = await base(command, args);
        result.session.session_id = "healthy";
        return result;
      }
      if (command === "close_session") return;
      if (command !== "browse_page") return base(command, args);
      const index = args.request.page;
      const session = args.sessionId;
      window.pageRequests.push([session, index]);
      if (session === "fixture" && index === 1) throw new Error("sqlite browse failed: " + message);
      return {
        ...(await base(command, args)),
        columns: ["name"],
        rows: [[{ kind: "text", value: session + " row" }]],
        page: index,
        truncated: session === "fixture",
      };
    };
  }, failure);

  const grid = await openGrid(page, "Browse");
  await page.keyboard.press("Control+o");
  await page.getByRole("alert").filter({ hasText: "sqlite open failed: " + failure }).waitFor();
  assert.equal(await grid.getByRole("gridcell").first().innerText(), "fixture row");
  await page.getByRole("button", { name: "Next", exact: true }).click();
  const browse = page.locator(".browse-panel");
  await browse.getByRole("alert").filter({ hasText: "sqlite browse failed: " + failure }).waitFor();
  assert.equal(await grid.count(), 0);
  assert.equal(await browse.getByText(/No rows on this page|End of this browse result/).count(), 0);
  await page.keyboard.press("Control+o");
  await page.locator("textarea.sql").waitFor();
  await settle(page);
  assert.equal(await page.getByRole("alert").count(), 0);
  const reads = () => page.evaluate(() => window.pageRequests);
  assert.deepEqual(await reads(), [["fixture", 0], ["fixture", 1]]);
  await openGrid(page, "Browse");
  assert.equal(await grid.getByRole("gridcell").first().innerText(), "healthy row");
  assert.deepEqual(await reads(), [["fixture", 0], ["fixture", 1], ["healthy", 0]]);
});

test("Browse toolbar, menu and palette share pager bounds and focus an enabled filter", async (t) => {
  const page = await connectedPage(t);
  await page.evaluate(() => {
    const base = window.__TAURI_INTERNALS__.invoke;
    window.pageRequests = [];
    window.__TAURI_INTERNALS__.invoke = async (command, args) => {
      if (command === "describe_object") {
        return { name: "items", kind: "table", columns: [{ name: "name", type_affinity: "TEXT" }] };
      }
      if (command !== "browse_page") return base(command, args);
      const index = args.request.page;
      window.pageRequests.push(index);
      return {
        ...(await base(command, args)),
        columns: ["name"],
        rows: [[{ kind: "text", value: "Page result " + index }]],
        page: index,
        truncated: index === 0,
      };
    };
  });

  const previous = page.getByRole("button", { name: "Previous", exact: true });
  const next = page.getByRole("button", { name: "Next", exact: true });
  const filterColumn = page.getByRole("combobox", { name: "Filter column" });
  const filterValue = page.getByRole("textbox", { name: "Filter value" });
  await openGrid(page, "Browse");
  assert.ok(await filterValue.isDisabled());
  await (await menu(page, "Data")).getByRole("menuitem", { name: /^Filter…/ }).press("Enter");
  assert.ok(await filterColumn.evaluate((el) => el === document.activeElement));
  await filterColumn.selectOption("name");
  await (await paletteCommand(page, "Filter…")).click();
  assert.ok(await filterValue.isEnabled());
  assert.ok(await filterValue.evaluate((el) => el === document.activeElement));
  assert.deepEqual(await page.evaluate(() => window.pageRequests), [0], "focus commands do not reload");

  assert.ok(await previous.isDisabled());
  assert.ok(await next.isEnabled());
  const earlier = await paletteCommand(page, "Previous page");
  assert.equal(await earlier.getAttribute("aria-disabled"), "true");
  assert.match(await earlier.textContent(), /There is no previous page/);
  await page.keyboard.press("Enter");
  await page.keyboard.press("Escape");
  const firstMenu = await menu(page, "Data");
  const firstPrevious = firstMenu.getByRole("menuitem", { name: /^Previous page/ });
  assert.equal(await firstPrevious.getAttribute("aria-disabled"), "true");
  await firstPrevious.press("Enter");
  assert.deepEqual(await page.evaluate(() => window.pageRequests), [0]);
  await firstMenu.getByRole("menuitem", { name: /^Next page/ }).press("Enter");
  await page.getByText("Page 2", { exact: true }).waitFor();

  assert.ok(await previous.isEnabled());
  assert.ok(await next.isDisabled());
  const lastMenu = await menu(page, "Data");
  assert.equal(await lastMenu.getByRole("menuitem", { name: /^Previous page/ }).getAttribute("aria-disabled"), "false");
  const lastNext = lastMenu.getByRole("menuitem", { name: /^Next page/ });
  assert.equal(await lastNext.getAttribute("aria-disabled"), "true");
  assert.match(await lastNext.textContent(), /There is no next page/);
  await lastNext.press("Enter");
  await page.keyboard.press("Escape");
  const later = await paletteCommand(page, "Next page");
  assert.equal(await later.getAttribute("aria-disabled"), "true");
  await page.keyboard.press("Enter");
  await page.keyboard.press("Escape");
  assert.deepEqual(await page.evaluate(() => window.pageRequests), [0, 1]);

  await (await paletteCommand(page, "Previous page")).click();
  await page.getByText("Page 1", { exact: true }).waitFor();
  await next.click();
  await page.getByText("Page 2", { exact: true }).waitFor();
  assert.deepEqual(await page.evaluate(() => window.pageRequests), [0, 1, 0, 1]);
});

test("pending Browse blocks Run on both tabs until the page arrives", async (t) => {
  const page = await connectedPage(t);
  await page.evaluate(() => {
    const base = window.__TAURI_INTERNALS__.invoke;
    window.reviewCount = 0;
    window.__TAURI_INTERNALS__.invoke = async (command, args) => {
      if (command === "review_statement") {
        window.reviewCount++;
        await new Promise((resolve) => { window.releaseReview = resolve; });
      }
      if (command !== "browse_page") return base(command, args);
      const index = args.request.page;
      if (index === 1) {
        await new Promise((resolve) => { window.releaseNextPage = resolve; });
      }
      return { ...(await base(command, args)), page: index, truncated: index === 0 };
    };
  });
  const browseTab = page.getByRole("tab", { name: "Browse", exact: true });
  const queryTab = page.getByRole("tab", { name: "Query", exact: true });
  const next = page.getByRole("button", { name: "Next", exact: true });
  const run = page.getByRole("button", { name: "Run", exact: true });
  await openGrid(page, "Browse");
  await next.click();
  await page.waitForFunction(() => typeof window.releaseNextPage === "function");

  const data = await menu(page, "Data");
  for (const label of ["Next page", "Refresh page", "Reset view"]) {
    assert.equal(await data.getByRole("menuitem", { name: new RegExp(label) }).getAttribute("aria-disabled"), "true");
  }
  assert.equal(await data.getByRole("menuitem", { name: /^Filter…/ }).getAttribute("aria-disabled"), "false");
  await page.keyboard.press("Escape");
  const query = await menu(page, "Query");
  const runMenu = query.getByRole("menuitem", { name: /^Run current/ });
  assert.equal(await runMenu.getAttribute("aria-disabled"), "true");
  await runMenu.press("Enter");
  await page.keyboard.press("Escape");
  const runPalette = await paletteCommand(page, "Run current");
  assert.equal(await runPalette.getAttribute("aria-disabled"), "true");
  assert.match(await runPalette.textContent(), /Another operation is using this session/);
  await page.keyboard.press("Enter");
  await page.keyboard.press("Escape");

  const sort = page.getByRole("combobox", { name: "Sort column" });
  await sort.focus();
  await page.keyboard.press("Control+Enter");
  await page.keyboard.press("Meta+Enter");
  assert.equal(await browseTab.getAttribute("aria-selected"), "true");
  assert.ok(await sort.evaluate((el) => el === document.activeElement));
  await queryTab.click();
  assert.ok(await run.isDisabled());
  const cancel = page.getByRole("button", { name: "Cancel", exact: true });
  const exportButton = page.getByRole("button", { name: "Export query SQL", exact: true });
  assert.ok(await cancel.isEnabled());
  assert.ok(await exportButton.isDisabled());
  await page.getByRole("textbox", { name: "SQL editor" }).press("Control+Enter");
  assert.equal(await page.evaluate(() => window.reviewCount), 0);

  await page.evaluate(() => window.releaseNextPage());
  await page.waitForFunction(() => !document.querySelector(".query-panel button.primary").disabled);
  assert.ok(await cancel.isDisabled());
  assert.ok(await exportButton.isEnabled());
  await browseTab.click();
  await page.getByRole("combobox", { name: "Sort column" }).press("Control+Enter");
  await page.waitForFunction(() => window.reviewCount === 1);
  assert.equal(await queryTab.getAttribute("aria-selected"), "true");
  assert.ok(await page.getByRole("textbox", { name: "SQL editor" }).evaluate((el) => el === document.activeElement));

  // Query now owns the interactive lane even if Browse is visible.
  await browseTab.click();
  assert.ok(await page.getByRole("button", { name: "Previous", exact: true }).isDisabled());
  assert.ok(await page.getByRole("button", { name: "Reset", exact: true }).isDisabled());
  const busyRefresh = await paletteCommand(page, "Refresh page");
  assert.equal(await busyRefresh.getAttribute("aria-disabled"), "true");
  await page.keyboard.press("Escape");
  await page.evaluate(() => window.releaseReview());
  await page.waitForFunction(() => !document.querySelector(".pager button").disabled);
  assert.ok(await page.getByRole("button", { name: "Previous", exact: true }).isEnabled());
});

test("active cell follows clicks, arrows and Shift+F10 across workspaces", async (t) => {
  const page = await connectedPage(t);
  const grid = await openGrid(page, "Query");
  await grid.getByText("1,1", { exact: true }).click();
  await grid.getByText("2,2", { exact: true }).click();
  await page.keyboard.press("ArrowLeft");
  assert.equal(await page.locator(":focus").textContent(), "2,1");
  await page.keyboard.press("Shift+F10");
  await page.getByRole("menuitem", { name: "Copy raw value" }).click();
  assert.equal(await page.evaluate(() => window.copied), "2,1");
  await grid.getByText("1,2", { exact: true }).click();
  await (await menu(page, "Data")).getByText("Inspect value").click();
  const dialog = page.getByRole("dialog", { name: /Inspect value.*column_2.*row 2/ });
  assert.equal(await dialog.locator("textarea").first().inputValue(), "1,2");
  await page.keyboard.press("Escape");
  assert.equal(await page.locator(":focus").textContent(), "1,2");

  const browse = await openGrid(page, "Browse");
  await browse.getByRole("columnheader").first().click();
  const data = await menu(page, "Data");
  assert.equal(await data.getByRole("menuitem", { name: /Inspect value/ }).getAttribute("aria-disabled"), "true");
  await page.keyboard.press("Escape");
  await (await menu(page, "Edit")).getByText("Copy", { exact: true }).click();
  assert.equal(await page.evaluate(() => window.copied), "items", "selected object, never hidden Query data");
  await page.getByRole("tab", { name: "Browse" }).focus();
  await page.keyboard.press("ArrowLeft");
  assert.equal(await page.getByRole("tab", { name: "Query" }).getAttribute("aria-selected"), "true");
  await page.keyboard.press("End");
  assert.equal(await page.locator(":focus").textContent(), "Browse");
});

test("Browse retires scrolled targets, resets each page and refreshes open Activity", async (t) => {
  const page = await connectedPage(t);
  await page.evaluate(() => {
    const base = window.__TAURI_INTERNALS__.invoke;
    let count = 0;
    window.__TAURI_INTERNALS__.invoke = async (command, args) => {
      if (command === "list_history") {
        if (!count) return new Promise((resolve) => { window.finishOldList = () => resolve([]); });
        return [{ sql: "SELECT page " + count, kind: "read", outcome: "succeeded", executed_at: 1 }];
      }
      const result = await base(command, args);
      if (command === "browse_page") {
        result.page = count++;
        result.truncated = count === 1;
        if (count === 2) result.rows = result.rows.slice(5, 6);
      }
      return result;
    };
  });
  const toggle = page.getByRole("button", { name: "Activity", exact: true });
  await toggle.click();
  const grid = await openGrid(page, "Browse");
  await page.getByText("Paging method: unstable offset.").waitFor();
  await page.getByText("SELECT page 1").waitFor();
  await page.evaluate(() => window.finishOldList());
  await settle(page);
  assert.ok(await page.getByText("SELECT page 1").isVisible());
  await toggle.click();
  await grid.getByText("1,1", { exact: true }).click();
  await page.keyboard.press("Shift+F10");
  await page.getByRole("menu").waitFor();
  const scroll = grid.locator("..");
  await scroll.evaluate((el) => el.scrollTo(el.scrollWidth, el.scrollHeight));
  await settle(page);
  assert.equal(await page.getByRole("menu").count(), 0, "retire the cell menu with its target");
  await page.keyboard.press("Enter");
  assert.equal(await page.evaluate(() => window.copied), undefined);
  assert.equal(await grid.locator('[tabindex="0"]').count(), 1);
  assert.equal(await grid.locator(":focus").getAttribute("role"), "columnheader");
  await page.keyboard.press("ArrowDown");
  assert.equal(await grid.locator(":focus").getAttribute("role"), "gridcell");
  await page.getByRole("button", { name: "Next", exact: true }).click();
  await page.getByText("Page 2", { exact: true }).waitFor();
  await settle(page);
  assert.deepEqual(await scroll.evaluate((el) => [el.scrollTop, el.scrollLeft]), [0, 0]);
  assert.equal(await grid.locator('[tabindex="0"]').textContent(), "column_0");
  assert.equal(await grid.getByRole("gridcell").first().textContent(), "5,0");
});

test("malformed rows and inline binary values stay inert beside usable data", async (t) => {
  const page = await connectedPage(t);
  const errors = [];
  page.on("pageerror", (e) => errors.push(e.message));
  await page.evaluate(() => {
    const base = window.__TAURI_INTERNALS__.invoke;
    const good = { kind: "text", value: "kept" };
    const bad = { kind: "binary", value: { byte_length: 1, content: { kind: "inline_base64", value: "%" } } };
    window.__TAURI_INTERNALS__.invoke = async (command, args) => {
      if (command === "start_query") {
        return { columns: [], rows: [null, [bad, good], [good]], truncated: false };
      }
      return base(command, args);
    };
  });
  const grid = await openGrid(page, "Query");
  assert.equal(await grid.getByText("Unavailable", { exact: true }).count(), 5);
  await grid.getByRole("gridcell").nth(2).focus();
  await page.keyboard.press("Shift+F10");
  assert.equal(await page.getByRole("menu").count(), 0);
  await page.keyboard.press("ArrowRight");
  await page.keyboard.press("Shift+F10");
  await page.getByRole("menuitem", { name: "Copy display value" }).click();
  assert.equal(await page.evaluate(() => window.copied), "kept");
  assert.deepEqual(errors, []);
});

test("landmarks, roving menu focus and compact layout at 512 by 350", async (t) => {
  const page = await connectedPage(t, false);
  await page.setViewportSize({ width: 512, height: 350 });
  await page.locator(".skip-link").focus();
  await page.keyboard.press("Enter");
  assert.equal(await page.locator(":focus").getAttribute("id"), "main-content");
  await page.keyboard.press("F6");
  assert.equal(await page.locator(":focus").innerText(), "File");
  await page.keyboard.press("ArrowRight");
  assert.equal(await page.locator(":focus").innerText(), "Edit");
  assert.equal(await page.getByRole("menubar").locator('[tabindex="0"]').count(), 1);
  await page.keyboard.press("F6");
  assert.equal(await page.locator(":focus").innerText(), "Open SQLite Database");
  await page.keyboard.press("Enter");
  const editor = page.getByRole("textbox", { name: "SQL editor" });
  await editor.waitFor();
  for (const name of ["Data", "View", "Help"]) {
    const popup = await menu(page, name);
    const box = await popup.boundingBox();
    assert.ok(box.x >= 0 && box.x + box.width <= 512 && box.y + box.height <= 350, name);
    await page.mouse.click(15, 322);
    assert.equal(await popup.count(), 0);
  }
  await menu(page, "File");
  await editor.focus();
  assert.equal(await page.getByRole("menu").count(), 0);
  await page.keyboard.press("F10");
  assert.equal(await page.locator(":focus").innerText(), "File");
  for (const pane of ["Query", "Browse"]) {
    await openGrid(page, pane);
    await settle(page);
    const widths = await page.evaluate(() =>
      ["body", ".sidebar", ".workspace-pane:not([hidden])"].map((selector) => {
        const el = document.querySelector(selector);
        return el.scrollWidth - el.clientWidth;
      }),
    );
    assert.deepEqual(widths, [0, 0, 0], pane);
  }
});

test("palette isolates shortcuts and pointer input, Settings wraps reverse Tab", async (t) => {
  const page = await connectedPage(t);
  await page.evaluate(() => {
    const base = window.__TAURI_INTERNALS__.invoke;
    window.commands = [];
    window.__TAURI_INTERNALS__.invoke = async (command, args) => {
      window.commands.push(command);
      return base(command, args);
    };
  });
  const editor = page.locator("textarea.sql");
  await editor.focus();
  await page.keyboard.press("Control+k");
  const input = page.getByRole("combobox", { name: /Search commands/ });
  for (const key of ["End", "Home"]) {
    await page.keyboard.press(key);
    const visible = await input.evaluate((el, direction) => {
      const current = document.getElementById(el.getAttribute("aria-activedescendant"));
      const list = document.getElementById(el.getAttribute("aria-controls"));
      const options = list.querySelectorAll('[role="option"]');
      const target = direction === "Home" ? options[0] : options[options.length - 1];
      const option = current.getBoundingClientRect();
      const bounds = list.getBoundingClientRect();
      return current === target && option.top >= bounds.top && option.bottom <= bounds.bottom;
    }, key);
    assert.ok(visible, key + " keeps the highlighted command in view");
  }
  await input.fill("Run current");
  for (const key of ["F6", "F1", "F10", "Control+o", "Control+Enter", "Meta+Enter", "Control+t"]) {
    await page.keyboard.press(key);
    assert.ok(await input.evaluate((el) => el === document.activeElement), key);
  }
  for (const selector of [".banner button", ".statusbar .mode-toggle", ".statusbar .activity-toggle"]) {
    const box = await page.locator(selector).first().boundingBox();
    await page.mouse.click(box.x + box.width / 2, box.y + box.height / 2);
    assert.equal(await page.locator('[role="menu"], [role="dialog"]').count(), 1);
    assert.equal(await page.locator(".activity-toggle").getAttribute("aria-pressed"), "false");
  }
  assert.deepEqual(await page.evaluate(() => window.commands), []);
  await page.keyboard.press("Escape");
  assert.ok(await editor.evaluate((el) => el === document.activeElement));
  await page.keyboard.press("Control+k");
  await input.fill("Settings");
  await page.keyboard.press("Enter");
  const settings = page.getByRole("dialog", { name: "Settings" });
  await settings.waitFor();
  await page.keyboard.press("Shift+Tab");
  assert.equal(await page.locator(":focus").innerText(), "Close");
  await page.keyboard.press("Tab");
  assert.match(await page.locator(":focus").innerText(), /Clear all activity/);
  await page.keyboard.press("Escape");
  assert.ok(await editor.evaluate((el) => el === document.activeElement));
});

test("draft shutdown blocks late edits and shortcuts until the native window goes away", async (t) => {
  const page = await connectedPage(t);
  const editor = page.locator("textarea.sql");
  await editor.focus();
  await page.evaluate(() => {
    const base = window.__TAURI_INTERNALS__.invoke;
    window.savedTexts = [];
    window.__TAURI_INTERNALS__.invoke = async (command, args) => {
      if (command !== "save_draft") return base(command, args);
      window.savedTexts.push(args.text);
      await new Promise((resolve) => { window.finishSave = resolve; });
    };
    const field = document.querySelector("textarea.sql");
    field.value = "UPDATE items SET label = 5";
    field.dispatchEvent(new Event("input", { bubbles: true }));
    window.requestShutdown(1);
    window.requestShutdown(1);
  });
  const modal = page.locator(".shutdown-dialog:modal");
  await modal.waitFor();
  await page.waitForFunction(() => window.finishSave !== undefined);
  assert.deepEqual(await page.evaluate(() => window.shutdownReplies), []);
  await editor.evaluate((field) => field.focus());
  await page.keyboard.type("late edit");
  await page.keyboard.press("Control+Enter");
  await page.keyboard.press("Escape");
  assert.ok(await modal.isVisible());
  assert.equal(await editor.inputValue(), "UPDATE items SET label = 5");
  await page.evaluate(() => window.finishSave());
  await page.waitForFunction(() => window.shutdownReplies.length > 0);
  assert.deepEqual(await page.evaluate(() => window.shutdownReplies), [{ token: 1, allow: true }]);
  assert.deepEqual(await page.evaluate(() => window.savedTexts), ["UPDATE items SET label = 5"]);
  await page.keyboard.press("Control+Enter");
  assert.equal(await page.evaluate(() => window.starts), 0);
  assert.ok(await modal.isVisible());
});

test("draft shutdown takes focus above Settings and requires explicit discard on failure", async (t) => {
  const page = await connectedPage(t);
  await page.evaluate(() => {
    const base = window.__TAURI_INTERNALS__.invoke;
    window.__TAURI_INTERNALS__.invoke = async (command, args) => {
      if (command === "save_draft") throw new Error("private diagnostic");
      return base(command, args);
    };
  });
  const editor = page.locator("textarea.sql");
  await editor.fill("SELECT 123");
  await page.keyboard.press("Control+k");
  const search = page.getByRole("combobox", { name: /Search commands/ });
  await search.fill("Settings");
  await search.press("Enter");
  const settings = page.getByRole("dialog", { name: "Settings" });
  await settings.waitFor();
  const invoker = settings.getByRole("button", { name: "Close", exact: true });
  await invoker.focus();
  await page.evaluate(() => window.requestShutdown(1));
  const dialog = page.getByRole("dialog", { name: "Draft not saved" });
  const keep = dialog.getByRole("button", { name: "Keep editing" });
  const discard = dialog.getByRole("button", { name: "Discard unsaved changes and close" });
  await keep.waitFor();
  assert.ok(await keep.evaluate((el) => el === document.activeElement));
  assert.doesNotMatch(await dialog.innerText(), /private diagnostic|SELECT 123/);
  await page.keyboard.press("Shift+Tab");
  assert.ok(await discard.evaluate((el) => el === document.activeElement));
  await page.keyboard.press("Tab");
  assert.ok(await keep.evaluate((el) => el === document.activeElement));
  await page.keyboard.press("Control+Enter");
  assert.deepEqual(await page.evaluate(() => window.shutdownReplies), []);
  await page.keyboard.press("Escape");
  await dialog.waitFor({ state: "hidden" });
  assert.ok(await invoker.evaluate((el) => el === document.activeElement));
  await page.keyboard.press("Escape");
  assert.ok(await editor.evaluate((el) => el === document.activeElement));
  assert.equal(await editor.inputValue(), "SELECT 123");
  await page.evaluate(() => window.requestShutdown(2));
  await keep.waitFor();
  await page.addScriptTag({ content: axe.source });
  const violations = await page.evaluate(async () =>
    (await window.axe.run(document, { resultTypes: ["violations"] })).violations.map(({ id }) => id),
  );
  assert.deepEqual(violations, []);
  await discard.click();
  assert.deepEqual(await page.evaluate(() => window.shutdownReplies), [
    { token: 1, allow: false }, { token: 2, allow: true },
  ]);
  assert.equal(await page.evaluate(() => window.starts), 0);
});

test("late write classification cannot stack a review on the command palette", async (t) => {
  const page = await connectedPage(t);
  await page.evaluate(() => {
    const base = window.__TAURI_INTERNALS__.invoke;
    window.writes = 0;
    window.__TAURI_INTERNALS__.invoke = async (command, args) => {
      if (command === "review_statement") {
        await new Promise((resolve) => { window.finishReview = resolve; });
        return { class: "data_write", primary_verb: "UPDATE", multi_statement: false,
          destructive: false, review_id: "fixture" };
      }
      if (command === "execute_mutation") window.writes++;
      return base(command, args);
    };
  });
  await page.locator("textarea.sql").fill("UPDATE items SET label = 'example'");
  await page.keyboard.press("Control+Enter");
  await page.waitForFunction(() => window.finishReview !== undefined);
  await page.keyboard.press("Control+k");
  await page.getByRole("combobox", { name: /Search commands/ }).waitFor();
  await page.evaluate(() => window.finishReview());
  await settle(page);
  assert.equal(await page.locator('[role="dialog"]').count(), 1);
  await page.keyboard.press("Escape");
  await page.getByText(/Nothing executed.*run again to review/).waitFor();
  assert.equal(await page.evaluate(() => window.writes), 0);
});

test("finishing Browse preserves a running Query and its Cancel command", async (t) => {
  const page = await connectedPage(t);
  await page.evaluate(() => {
    const base = window.__TAURI_INTERNALS__.invoke;
    window.__TAURI_INTERNALS__.invoke = async (command, args) => {
      if (command === "start_query") await new Promise((resolve) => { window.finishQuery = resolve; });
      return base(command, args);
    };
  });
  await page.locator("textarea.sql").focus();
  await page.keyboard.press("Control+Enter");
  await page.waitForFunction(() => window.finishQuery !== undefined);
  await openGrid(page, "Browse");
  const popup = await menu(page, "Query");
  const cancel = popup.getByRole("menuitem", { name: /Cancel/ });
  assert.equal(await cancel.getAttribute("aria-disabled"), "false");
  await page.evaluate(() => window.finishQuery());
  await settle(page);
  assert.equal(await cancel.getAttribute("aria-disabled"), "true");
});

test("Run from Browse cannot borrow an old Query cell during a delayed read", async (t) => {
  const page = await connectedPage(t);
  const query = await openGrid(page, "Query");
  await query.getByText("1,1", { exact: true }).click();
  const browse = await openGrid(page, "Browse");
  await browse.getByText("2,2", { exact: true }).click();
  await page.evaluate(() => {
    const base = window.__TAURI_INTERNALS__.invoke;
    window.__TAURI_INTERNALS__.invoke = async (command, args) => {
      if (command === "start_query") await new Promise((resolve) => { window.releaseRead = resolve; });
      return base(command, args);
    };
  });
  await page.keyboard.press("Control+Enter");
  await page.waitForFunction(() => window.releaseRead !== undefined);
  assert.ok(await page.locator("textarea.sql").evaluate((el) => el === document.activeElement));
  const data = await menu(page, "Data");
  const raw = data.getByRole("menuitem", { name: /Copy raw value/ });
  assert.equal(await raw.getAttribute("aria-disabled"), "true");
  await page.evaluate(() => window.releaseRead());
  await page.waitForFunction(() => window.starts === 2);
  assert.equal(await raw.getAttribute("aria-disabled"), "true");
  await page.keyboard.press("Escape");
  await query.getByText("3,1", { exact: true }).click();
  await (await menu(page, "Data")).getByText("Copy raw value").click();
  assert.equal(await page.evaluate(() => window.copied), "3,1");
});

async function populateActivity(page) {
  await page.evaluate(() => {
    const base = window.__TAURI_INTERNALS__.invoke;
    window.__TAURI_INTERNALS__.invoke = async (command, args) => {
      if (command === "list_history") {
        return Array.from({ length: 20 }, (_, i) => ({
          sql: "SELECT " + i,
          kind: "read",
          outcome: "succeeded",
          executed_at: 1,
        }));
      }
      return base(command, args);
    };
  });
  const toggle = page.getByRole("button", { name: "Activity", exact: true });
  await toggle.press("Enter");
  const history = page.getByRole("region", { name: "Activity" });
  await history.getByRole("listitem").last().waitFor();
  return history;
}

test("axe checks the SQLite workflow including overlays and populated history", async (t) => {
  const page = await connectedPage(t, false);
  // Only the test page receives axe. Never send SQL, values or DOM snippets to the test log.
  await page.addScriptTag({ content: axe.source });
  const scan = async (screen) => {
    await settle(page);
    const violations = await page.evaluate(async () => {
      const result = await window.axe.run(document, { resultTypes: ["violations"] });
      return result.violations.map(({ id, impact, nodes }) => [id, impact, nodes.length]);
    });
    assert.deepEqual(violations, [], screen);
  };
  await scan("Open SQLite");
  await page.keyboard.press("Control+o");
  await page.locator("textarea.sql").waitFor();
  await scan("Query editor");
  await page.keyboard.press("Control+k");
  const search = page.getByRole("combobox", { name: /Search commands/ });
  await search.waitFor();
  await scan("Command palette");
  await search.fill("Settings");
  await search.press("Enter");
  await page.getByRole("dialog", { name: "Settings" }).waitFor();
  await scan("Settings");
  await page.keyboard.press("Escape");

  const grid = await openGrid(page, "Query");
  await scan("Query results");
  await grid.getByRole("gridcell").first().press("Shift+F10");
  const inspect = page.getByRole("menuitem", { name: "Inspect value" });
  await inspect.waitFor();
  await scan("Grid context menu");
  await inspect.press("Enter");
  await page.getByRole("dialog").waitFor();
  await scan("Inspect value");
  await page.keyboard.press("Escape");
  await openGrid(page, "Browse");
  await scan("Browse");
  await populateActivity(page);
  await scan("Activity");
  await page.locator(".activity-toggle").press("Enter");

  await page.getByRole("tab", { name: "Query", exact: true }).press("Enter");
  await page.evaluate(() => {
    const base = window.__TAURI_INTERNALS__.invoke;
    window.__TAURI_INTERNALS__.invoke = async (command, args) => {
      if (command !== "review_statement") return base(command, args);
      return {
        class: "data_write",
        primary_verb: "UPDATE",
        multi_statement: false,
        destructive: false,
        review_id: "fixture",
      };
    };
  });
  const editor = page.locator("textarea.sql");
  await editor.fill("UPDATE items SET label = 'example'");
  await editor.press("Control+Enter");
  await page.getByRole("dialog").waitFor();
  await scan("Statement review");
  await page.keyboard.press("Escape");
});

test("Activity scrolls by keyboard and its inline confirmation restores focus", async (t) => {
  const page = await connectedPage(t);
  const history = await populateActivity(page);
  const focused = (locator) => locator.evaluate((el) => document.activeElement === el);
  assert.ok(await focused(history));
  assert.equal(await history.evaluate((el) => el.tabIndex), 0);
  await page.keyboard.press("PageDown");
  await page.waitForFunction(() => document.querySelector(".activity-panel").scrollTop > 0);
  await page.keyboard.press("Tab");
  const clear = history.getByRole("button", { name: "Clear…" });
  assert.ok(await focused(clear));
  await page.keyboard.press("Enter");
  await settle(page);
  assert.ok(await focused(history.getByRole("button", { name: "Cancel" })));
  await page.keyboard.press("Escape");
  await settle(page);
  assert.ok(await focused(clear));
  await page.keyboard.press("Shift+Tab");
  assert.ok(await focused(history));
});

for (const [width, height, textSize] of [
  [512, 350, 100],
  [1024, 700, 200],
  [256, 175, 100],
]) {
  test(`Populated Activity leaves Query usable at ${width}×${height}, ${textSize}% text`, async (t) => {
    const page = await connectedPage(t);
    await page.setViewportSize({ width, height });
    await page.emulateMedia({ forcedColors: "active", reducedMotion: "reduce" });
    await page.evaluate((size) => {
      document.documentElement.style.fontSize = size + "%";
    }, textSize);
    const grid = await openGrid(page, "Query");
    const history = await populateActivity(page);
    await settle(page);
    const pane = page.getByRole("tabpanel", { name: "Query" });
    assert.ok((await pane.boundingBox()).height >= 64, "room for the header and a result");
    assert.ok((await history.locator(".sql").first().boundingBox()).width > 0);
    for (const control of [".mode-toggle", ".activity-toggle", ".expand"]) {
      const button = page.locator(control).first();
      // The narrowest view stacks the navigator above the workspace.
      await button.scrollIntoViewIfNeeded();
      const box = await button.boundingBox();
      assert.ok(box.width >= 24 && box.height >= 24 && box.y >= 0 && box.y + box.height <= height, control);
    }
    assert.ok(await page.getByRole("tablist").evaluate((el) => el.scrollWidth <= el.clientWidth));
    await grid.getByRole("columnheader").first().press("ArrowDown");
    await page.keyboard.press("Control+End");
    await settle(page);
    const cell = page.locator('[role="gridcell"]:focus');
    assert.equal(await cell.textContent(), "239,89");
    assert.ok(await cell.evaluate((el) => {
      const box = el.getBoundingClientRect();
      return box.height === 32 && getComputedStyle(el).outlineStyle !== "none" &&
        document.elementFromPoint(box.left + box.width / 2, box.top + box.height / 2) === el;
    }), "the last focused cell is visible at the virtual row height");
    assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
  });
}

for (const surface of ["Command palette", "Settings"]) {
  test("a cancelled picker restores Open after closing " + surface, async (t) => {
    const page = await connectedPage(t, false);
    await page.evaluate(() => {
      const base = window.__TAURI_INTERNALS__.invoke;
      window.__TAURI_INTERNALS__.invoke = (command, args) => {
        if (command !== "connect_sqlite") return base(command, args);
        return new Promise((resolve) => {
          window.cancelPicker = () => resolve({ status: "cancelled" });
        });
      };
    });
    const open = page.getByRole("button", { name: "Open SQLite Database" });
    await open.press("Enter");
    await page.waitForFunction(() => typeof window.cancelPicker === "function");
    await page.keyboard.press("Control+k");
    const search = page.getByRole("combobox", { name: /Search commands/ });
    await search.waitFor();
    if (surface === "Settings") {
      await search.fill("Settings");
      await search.press("Enter");
    }
    const active = surface === "Settings" ? page.getByRole("dialog", { name: surface }) : search;
    await active.waitFor();
    await page.evaluate(() => window.cancelPicker());
    await settle(page);
    assert.ok(await active.evaluate((el) => el === document.activeElement));
    await page.keyboard.press("Escape");
    await active.waitFor({ state: "hidden" });
    await settle(page);
    assert.ok(await open.evaluate((el) => el === document.activeElement));
  });
}

test("a background Query announces its final row count without leaving Browse", async (t) => {
  const page = await connectedPage(t);
  await openGrid(page, "Browse");
  await page.getByRole("tab", { name: "Query", exact: true }).press("Enter");
  await page.evaluate(() => {
    const base = window.__TAURI_INTERNALS__.invoke;
    window.__TAURI_INTERNALS__.invoke = async (command, args) => {
      if (command === "next_batch" && args.token === "100") {
        await new Promise((resolve) => {
          window.finishBatch = resolve;
        });
      }
      return base(command, args);
    };
  });
  await page.locator("textarea.sql").press("Control+Enter");
  await page.waitForFunction(() => typeof window.finishBatch === "function");
  const browse = page.getByRole("tab", { name: "Browse", exact: true });
  await browse.press("Enter");
  await page.evaluate(() => window.finishBatch());
  await settle(page);
  // Role queries exclude live regions hidden by inactive tab panels.
  const completion = page.getByRole("status").filter({ hasText: "Query complete." });
  assert.equal(await completion.count(), 1);
  assert.equal(await completion.textContent(), "Query complete. 240 rows returned.");
  assert.equal(await browse.getAttribute("aria-selected"), "true");
  assert.ok(await browse.evaluate((el) => el === document.activeElement));
});
