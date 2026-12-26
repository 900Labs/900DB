import assert from "node:assert/strict";
import { readdirSync, realpathSync, statSync } from "node:fs";
import { resolve, sep } from "node:path";
import { test } from "node:test";
import { chromium } from "playwright-core";

test("offline help renders every page and searches the local index", async (t) => {
  const root = realpathSync("site");
  const origin = "https://help.invalid";
  const pages = readdirSync(root, { recursive: true }).filter((name) => name.endsWith(".html"));
  assert.ok(pages.includes("index.html"), "Run make docs first");
  const browser = await chromium.launch();
  t.after(() => browser.close());
  const context = await browser.newContext({ serviceWorkers: "block" });
  const errors = [];
  await context.route("**/*", (route) => {
    const url = new URL(route.request().url());
    const name = decodeURIComponent(url.pathname.slice(1));
    const path = resolve(root, name, url.pathname.endsWith("/") ? "index.html" : "");
    if (
      url.origin !== origin ||
      !path.startsWith(root + sep) ||
      !statSync(path, { throwIfNoEntry: false })?.isFile() ||
      !realpathSync(path).startsWith(root + sep)
    ) {
      errors.push("Blocked a remote or missing help asset");
      return route.abort();
    }
    return route.fulfill({ path });
  });

  const page = await context.newPage();
  page.setDefaultTimeout(10000);
  page.on("pageerror", (error) => {
    errors.push(new URL(page.url()).pathname + " " + error.name);
  });
  for (const name of pages) {
    const response = await page.goto(origin + "/" + name);
    assert.ok(response.ok(), name);
    assert.ok((await page.locator("body").innerText()).trim(), name);
  }
  // MkDocs submits the URL query once the local search worker is ready.
  await page.goto(origin + "/?q=ripgrep");
  const result = page.locator('#mkdocs-search-results a[href*="local-setup/"]').first();
  await result.click();
  await page.locator("h2#run-from-source").waitFor();
  assert.match(page.url(), /\/development\/local-setup\//);
  await page.locator('p a[href*="getting-started/first-connection/"]').click();
  await page.locator("h2#open-the-sample").waitFor();
  const examples = await page.locator("pre code").allTextContents();
  assert.deepEqual(examples.map((example) => example.trim()), [
    "SELECT id, name, quantity FROM items ORDER BY id LIMIT 3;",
    "1,Item 001,2\n2,Item 002,4\n3,Item 003,6",
  ]);
  await page.getByRole("link", { name: "Filter rows", exact: true }).click();
  await page.waitForURL(origin + "/user-guide/browse-data/#filter-rows");
  const section = page.locator("h2#filter-rows");
  assert.equal((await section.innerText()).trim(), "Filter rows");
  await page.waitForFunction(() => {
    const rect = document.getElementById("filter-rows")?.getBoundingClientRect();
    return rect && rect.top >= 0 && rect.bottom <= window.innerHeight;
  });
  // Check both the engine matrix and the cross-page links in embedded help.
  for (const [path, name] of [
    ["reference/configuration", "SQLite controls"],
    ["development/test-strategy", "operation controls table"],
    ["reference/capability-matrix", "SQLite controls"],
  ]) {
    await page.goto(origin + "/" + path + "/");
    await page.getByRole("link", { name, exact: true }).click();
    await page.waitForURL(origin + "/reference/capability-matrix/#sqlite-operation-controls");
    await page.locator("h2#sqlite-operation-controls").waitFor();
  }
  const table = page.getByRole("table").filter({ hasText: "Automatic statement deadline" });
  assert.deepEqual(await table.locator("tbody tr").evaluateAll((rows) =>
    rows.map((row) => Array.from(row.cells, (cell) => cell.textContent.trim()))
  ), [
    ["Manual cancellation", "Best effort"],
    ["Busy timeout", "500 ms for lock waits"],
    ["Automatic statement deadline", "None"],
  ]);
  for (const [path, name] of [
    ["reference/capability-matrix", "Browse limits"],
    ["reference/capability-matrix", "Query limits"],
    ["development/test-strategy", "result limits table"],
    ["databases/sqlite", "preview limits"],
    ["reference/configuration", "SQLite result limits"],
    ["user-guide/query-workbench", "preview limits"],
    ["user-guide/browse-data", "size estimate"],
  ]) {
    await page.goto(origin + "/" + path + "/");
    await page.getByRole("link", { name, exact: true }).click();
    await page.waitForURL(origin + "/reference/capability-matrix/#sqlite-result-limits");
    await page.locator("h2#sqlite-result-limits").waitFor();
  }
  const limits = page.getByRole("table").filter({ hasText: "Query preview" });
  assert.deepEqual(await limits.locator("tbody tr").evaluateAll((rows) =>
    rows.map((row) => Array.from(row.cells, (cell) => cell.textContent.trim()))
  ), [
    ["Browse page", "100", "512 KiB"],
    ["Query batch", "100", "512 KiB"],
    ["Query preview", "1,000", "8 MiB"],
  ]);
  await page.getByText("Serialized JSON can be larger.", { exact: false }).waitFor();
  for (const [path, name] of [
    ["reference/capability-matrix", "Navigator limits"],
    ["reference/capability-matrix", "Column metadata"],
    ["user-guide/browse-data", "SQLite navigator limits"],
    ["development/test-strategy", "schema discovery table"],
    ["databases/sqlite", "schema limits"],
  ]) {
    await page.goto(origin + "/" + path + "/");
    await page.getByRole("link", { name, exact: true }).click();
    await page.waitForURL(origin + "/reference/capability-matrix/#sqlite-schema-discovery");
    await page.locator("h2#sqlite-schema-discovery").waitFor();
  }
  const schema = page.getByRole("table").filter({ hasText: "Navigator metadata" });
  assert.deepEqual(await schema.locator("tbody tr").evaluateAll((rows) =>
    rows.map((row) => Array.from(row.cells, (cell) => cell.textContent.trim()))
  ), [
    ["Objects", "First 10,000 tables and views in main, ordered by name"],
    ["Reserved names", "Exclude the literal prefix sqlite_ regardless of ASCII case"],
    ["Columns", "First 1,024 per object, loaded on demand"],
    ["Object and column names", "Nonempty, up to 256 UTF-8 bytes"],
    ["Declared types", "Up to 256 UTF-8 bytes, longer types hidden"],
    ["Incomplete metadata", "Warn even when all names are omitted"],
  ]);
  await page.getByText("Hiding a type keeps the column visible.", { exact: false }).waitFor();
  for (const [path, name] of [
    ["reference/capability-matrix", "Export scope and formats"],
    ["reference/capability-matrix", "Planned only"],
    ["user-guide/exports", "SQLite export limits"],
    ["development/test-strategy", "SQLite export table"],
    ["databases/sqlite", "SQLite export details"],
  ]) {
    await page.goto(origin + "/" + path + "/");
    await page.getByRole("link", { name, exact: true }).click();
    await page.waitForURL(origin + "/reference/capability-matrix/#sqlite-export");
    await page.locator("h2#sqlite-export").waitFor();
  }
  const exportTable = page.getByRole("table").filter({ hasText: "Export property" });
  assert.deepEqual(await exportTable.locator("tbody tr").evaluateAll((rows) =>
    rows.map((row) => Array.from(row.cells, (cell) => cell.textContent.trim()))
  ), [
    ["Source", "Current Query editor SQL, even beyond the preview limits"],
    ["Browse page, selection or Browse filter", "Unavailable"],
    ["CSV", "No header, formula protection enabled"],
    ["NDJSON", "One array of tagged values per row, in column order"],
    ["Invalid UTF-8 TEXT", "Opaque display marker in both formats"],
    ["TEXT or BLOB", "Up to 64 KiB per value, larger values stop the export"],
  ]);
  for (const [path, name] of [
    ["reference/capability-matrix", "export formats and examples"],
    ["reference/troubleshooting", "export formats"],
  ]) {
    await page.goto(origin + "/" + path + "/");
    await page.getByRole("link", { name, exact: true }).click();
    await page.waitForURL(origin + "/user-guide/exports/#formats");
    await page.locator("h2#formats").waitFor();
  }
  const output = await page.locator("pre code").allTextContents();
  assert.equal(output[0].trim(), ",,'=2+2");
  assert.deepEqual(JSON.parse(output[1]), [
    { kind: "null" }, { kind: "text", value: "" }, { kind: "text", value: "=2+2" },
  ]);
  for (const [path, name] of [
    ["reference/configuration", "SQLite workspace limits"],
    ["user-guide/settings", "SQLite workspace"],
    ["user-guide/activity-history", "SQLite workspace"],
    ["user-guide/query-workbench", "SQLite workspace"],
    ["development/test-strategy", "workspace claims"],
    ["databases/sqlite", "local workspace"],
  ]) {
    await page.goto(origin + "/" + path + "/");
    await page.getByRole("link", { name, exact: true }).click();
    await page.waitForURL(origin + "/reference/capability-matrix/#sqlite-workspace");
    await page.locator("h2#sqlite-workspace").waitFor();
  }
  const workspace = page.getByRole("table").filter({ hasText: "Shell feature" });
  assert.deepEqual(await workspace.locator("tbody tr").evaluateAll((rows) =>
    rows.slice(-3).map((row) => Array.from(row.cells, (cell) => cell.textContent.trim()))
  ), [
    ["Local activity history + clear", "Dev builds keep up to 100 saved entries, newest first. Clearing Activity keeps the draft."],
    ["Settings dialog", "Dev builds show the saved Activity count, clear action and local storage details."],
    ["Draft restore on startup", "Dev builds restore one saved draft of up to 64 KiB as text. It never runs automatically."],
  ]);
  await page.getByText("A failed save can leave the previous draft in place.", { exact: false }).waitFor();
  await page.getByText("Main window Close and macOS Quit wait for pending edits", { exact: false }).waitFor();
  await page.goto(origin + "/user-guide/query-workbench/");
  const guide = await page.locator("body").innerText();
  for (const phrase of ["Keep editing", "Discard unsaved changes and close", "force quit can lose pending edits"]) {
    assert.ok(guide.includes(phrase), phrase);
  }
  assert.ok(!guide.includes("Quitting during that delay can lose the last edit."));
  assert.deepEqual(errors, []);
  t.diagnostic(pages.length + " help pages and local search passed");
});
