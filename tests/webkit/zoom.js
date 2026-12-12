// Local renderer fixture only. Key events target this WebView, never the system keyboard.
(() => {
  const columns = Array.from({ length: 90 }, (_, i) => "column_" + i);
  const rows = Array.from({ length: 100 }, (_, i) =>
    columns.map((_, j) => ({ kind: "text", value: i + "," + j })));
  const object = { name: "items", kind: "table", columns: [] };
  const replies = {
    connect_sqlite: { status: "connected", session: { session_id: "fixture", engine: "sqlite", read_only: true } },
    discover: { objects: [object], truncated: false },
    describe_object: object,
    load_draft: "SELECT * FROM items",
    review_statement: {
      class: "read_only", review_id: null, primary_verb: "SELECT", multi_statement: false, destructive: false,
    },
    start_query: { columns, rows, truncated: false, next_token: null },
    browse_page: {
      columns, rows, object_name: "items", page: 0, page_size: 100, truncated: false,
      paging: "unstable", total_known: false,
    },
    list_history: Array.from({ length: 20 }, (_, i) => ({
      sql: "SELECT " + i, kind: "read", outcome: "succeeded", executed_at: 1,
    })),
  };
  window.__TAURI_INTERNALS__ = {
    invoke: async (name) => {
      if (!Object.hasOwn(replies, name)) throw new Error("Unexpected native command");
      return replies[name];
    },
  };

  const find = (selector) => document.querySelector(selector);
  const settle = () => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)));

  // WebKit's overlay scrollbar can intercept the center of the last row
  // immediately after a horizontal scroll. Wait for hit-testing to settle.
  async function exposed(cell) {
    const deadline = performance.now() + 2500;
    while (!visible(cell) && performance.now() < deadline) await settle();
    return document.activeElement === cell && visible(cell);
  }

  async function key(target, name, ctrlKey = false) {
    target.focus();
    if (document.activeElement !== target) throw new Error("Keyboard target unavailable");
    target.dispatchEvent(new KeyboardEvent("keydown", {
      key: name, ctrlKey, bubbles: true, cancelable: true,
    }));
    await settle();
  }

  function visible(element) {
    const rect = element.getBoundingClientRect();
    const hit = document.elementFromPoint(rect.x + rect.width / 2, rect.y + rect.height / 2);
    return rect.width > 0 && rect.height > 0 && element.contains(hit);
  }

  async function start() {
    find("main.connect button").click();
    await settle();
    await key(find("textarea.sql"), "Enter", true);
    await key(find('[role="treeitem"]'), "Enter");
    find(".activity-toggle").click();
    await settle();
  }

  window.checkZoom = async (scale) => {
    await settle();
    if (find("main.connect")) await start();
    const history = find(".activity-panel");
    history.focus();
    await settle();
    const checks = {
      viewport: innerWidth === 1024 / scale && innerHeight === 700 / scale,
      activity: document.activeElement === history && visible(history) &&
        history.querySelectorAll(".activity-row").length === 20,
      tabs: true, pane: true, overflow: document.documentElement.scrollWidth <= innerWidth,
    };
    async function selectPane(tab) {
      await key(find('[role="tab"][aria-selected="true"]'), tab === "query" ? "Home" : "End");
      const pane = find('[role="tabpanel"]:not([hidden])');
      const tabs = find('[role="tablist"]');
      checks.tabs &&= document.activeElement === find("#" + tab + "-tab") &&
        tabs.scrollWidth <= tabs.clientWidth &&
        [...tabs.querySelectorAll('[role="tab"]')].every(visible);
      checks.pane &&= pane.getAttribute("aria-labelledby") === tab + "-tab" &&
        pane.clientHeight >= 64 && visible(pane);
      return pane;
    }

    async function checkCell(pane, value) {
      const cell = document.activeElement;
      return pane.contains(cell) && cell.matches('[role="gridcell"]') &&
        cell.textContent === value && cell.getBoundingClientRect().height === 32 &&
        await exposed(cell);
    }

    // Leave both grids scrolled to the end before returning to either one.
    const workspaces = ["query", "browse"];
    for (const tab of workspaces) {
      const pane = await selectPane(tab);
      await key(pane.querySelector('[role="grid"] [tabindex="0"]'), "ArrowDown");
      await key(document.activeElement, "End", true);
      checks[tab] = await checkCell(pane, "99,89");
      checks.overflow &&= document.documentElement.scrollWidth <= innerWidth;
    }
    for (const tab of workspaces) {
      const pane = await selectPane(tab);
      // The grid's tab stop must still be the last cell before Ctrl+Home.
      pane.querySelector('[role="grid"] [tabindex="0"]').focus();
      await settle();
      checks[tab + "Retained"] = await checkCell(pane, "99,89");
      await key(document.activeElement, "Home", true);
      checks[tab + "Home"] = await checkCell(pane, "0,0");
      checks.overflow &&= document.documentElement.scrollWidth <= innerWidth;
    }
    return checks;
  };
})();
