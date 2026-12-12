// @vitest-environment happy-dom
//
// Context-menu App-shell integration proof (SPRINT-022 / M1-11/12).
//
// DOM-level proof over the REAL App shell (Svelte 5 `mount`) with the IPC
// module and `fetch` mocked, plus a mocked renderer-local clipboard:
//
// - Right-click AND `Shift+F10` / `ContextMenu` key open the target-specific
//   object (treeitem) and grid-cell menus; both open paths perform ZERO
//   fetches and ZERO IPC invokes (cached-only, AC-021 scope).
// - `db.refresh_metadata` is explicit-only: invocation triggers EXACTLY one
//   `discover`; open/navigate trigger none.
// - Copy paths (`edit.copy`, `object.copy_qualified_name`) execute with ZERO
//   IPC invokes through the mocked clipboard; both-fail surfaces the honest
//   "Copy failed." status.
// - `object.open` changes the tree selection; outside click closes and
//   restores focus; the menu never opens on column children, headers, or
//   empty areas; disconnect removes the tree so a stale object menu cannot
//   open.
// - No-fork: context items resolve through the SAME live `availability()`
//   evaluator (verbatim disabled reasons).
// - SPRINT-027 `view.context_menu`: the View-menu/palette dispatch opens the
//   SAME menu as Shift+F10 for the focused target (item-for-item parity),
//   the tracked-target focus determination treats the menubar/palette as
//   transparent, editor focus disables the entry with the exact reason, and
//   a stale tracked target hits the inert dispatch guard (honest transient
//   status, never an error).
//
// All names/paths/values are synthetic.

import { describe, it, expect, afterEach, vi } from "vitest";
import { mount, unmount } from "svelte";

const ipc = vi.hoisted(() => ({
  openHelp: vi.fn<(page?: string) => Promise<void>>(),
  connectSqlite: vi.fn(),
  discover: vi.fn(),
  describeObject: vi.fn(),
  executeQuery: vi.fn(),
  startQuery: vi.fn(),
  nextBatch: vi.fn(),
  browsePage: vi.fn(),
  cancelOperation: vi.fn(),
  exportQuery: vi.fn(),
  closeSession: vi.fn(),
  reviewStatement: vi.fn(),
  requestChangeSession: vi.fn(),
  leaveChangeSession: vi.fn(),
  executeMutation: vi.fn(),
  loadDraft: vi.fn(() => Promise.resolve(null as string | null)),
  saveDraft: vi.fn(() => Promise.resolve()),
  listHistory: vi.fn(() => Promise.resolve([] as never[])),
  clearHistory: vi.fn(() => Promise.resolve()),
}));

const clipboard = vi.hoisted(() => ({
  copyText: vi.fn<(text: string) => Promise<boolean>>(),
}));

vi.mock("./ipc", () => ipc);
vi.mock("./copy", () => clipboard);

import App from "../App.svelte";
import ContextMenu from "../components/ContextMenu.svelte";
import type { ContextMenuItem } from "../components/ContextMenu.svelte";
import { availability } from "./menu-model";
import type { AvailabilityContext } from "./menu-model";
import type { ObjectInfo } from "./ipc";
import type { DbValue as DbValueType } from "./dbvalue";

interface ResponseLike {
  ok: boolean;
}

const SYNTHETIC_OBJECTS: ObjectInfo[] = [
  {
    name: "synthetic_events",
    kind: "table",
    columns: [{ name: "id", type_affinity: "integer" }],
  },
  { name: "synthetic_invoices", kind: "view", columns: [] },
];

const SYNTHETIC_SESSION = {
  session_id: "synthetic-session",
  engine: "sqlite",
  read_only: true,
};

const SYNTHETIC_ROWS: DbValueType[][] = [
  [{ kind: "text", value: "alpha" }],
  [{ kind: "integer", value: { digits: "42", bits: 64, signed: true } }],
];

function flush(): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, 0));
}

async function settle(times = 5): Promise<void> {
  for (let i = 0; i < times; i++) await flush();
}

function stubFetch(handler: (input: string) => Promise<ResponseLike>): ReturnType<typeof vi.fn> {
  const fetchMock = vi.fn((input: unknown) => handler(String(input)));
  vi.stubGlobal("fetch", fetchMock);
  return fetchMock;
}

function mountApp(): { root: HTMLElement; cleanup: () => void } {
  const root = document.createElement("div");
  document.body.appendChild(root);
  const instance = mount(App, { target: root });
  return {
    root,
    cleanup: () => {
      unmount(instance);
      root.remove();
    },
  };
}

function contextMenu(): HTMLUListElement | null {
  return document.querySelector<HTMLUListElement>("ul[role='menu'][aria-label^='Actions for ']");
}

function menuItems(): HTMLLIElement[] {
  const menu = contextMenu();
  if (menu === null) return [];
  return Array.from(menu.querySelectorAll<HTMLLIElement>("li[role='menuitem']"));
}

function menuItem(label: string): HTMLLIElement | null {
  return menuItems().find((li) => li.textContent?.includes(label)) ?? null;
}

function objectTreeItem(name: string): HTMLLIElement | null {
  return (
    Array.from(document.querySelectorAll<HTMLLIElement>("[role='treeitem']")).find((li) =>
      li.textContent?.includes(name),
    ) ?? null
  );
}

function gridCells(): HTMLTableCellElement[] {
  return Array.from(document.querySelectorAll<HTMLTableCellElement>("td[role='gridcell']"));
}

async function connectSession(): Promise<void> {
  ipc.connectSqlite.mockImplementation(() => Promise.resolve({ status: "connected", session: SYNTHETIC_SESSION }));
  ipc.discover.mockImplementation(() => Promise.resolve({ objects: SYNTHETIC_OBJECTS, truncated: false }));
  ipc.browsePage.mockImplementation((
    _sid: string,
    objectName: string,
  ) =>
    Promise.resolve({
      object_name: objectName,
      columns: ["id"],
      rows: SYNTHETIC_ROWS,
      page: 0,
      page_size: 100,
      truncated: false,
      paging: "unstable",
      total_known: false,
    }),
  );
  const button = Array.from(document.querySelectorAll<HTMLButtonElement>("button")).find((b) =>
    b.textContent?.includes("Open SQLite Database"),
  );
  expect(button, "connect button must render").toBeTruthy();
  button!.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
  await settle();
}

async function selectFirstObject(): Promise<void> {
  objectTreeItem("synthetic_events")!
    .querySelector<HTMLButtonElement>("button.name")!
    .dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
  await flush();
}

  async function runQuery(): Promise<void> {
    ipc.reviewStatement.mockImplementation(() =>
      Promise.resolve({
        class: "read_only",
        primary_verb: "SELECT",
        multi_statement: false,
        destructive: false,
      }),
    );
    ipc.startQuery.mockImplementation(() => Promise.resolve({ columns: ["id"], rows: SYNTHETIC_ROWS, truncated: false }));
    ipc.browsePage.mockImplementation(() =>
      Promise.resolve({
        object_name: "synthetic_rows",
        columns: ["id"],
        rows: SYNTHETIC_ROWS,
        page: 0,
        page_size: 100,
        truncated: false,
        paging: "unstable",
        total_known: false,
      }),
    );
  const textarea = document.querySelector<HTMLTextAreaElement>("textarea.sql");
  expect(textarea, "SQL editor must render").toBeTruthy();
  textarea!.value = "SELECT id FROM synthetic_events";
  textarea!.dispatchEvent(new Event("input", { bubbles: true }));
  const run = Array.from(document.querySelectorAll<HTMLButtonElement>("button")).find(
    (b) => b.textContent === "Run",
  );
  run!.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
  await settle();
}

function objectRow(name: string): HTMLElement {
  const row = objectTreeItem(name)?.querySelector<HTMLElement>(".row");
  expect(row, `object row for ${name} must render`).toBeTruthy();
  return row!;
}

function rightClick(el: HTMLElement): void {
  el.dispatchEvent(
    new MouseEvent("contextmenu", {
      bubbles: true,
      cancelable: true,
      clientX: 40,
      clientY: 60,
    }),
  );
}

function key(el: HTMLElement, k: string, init: KeyboardEventInit = {}): void {
  el.dispatchEvent(
    new KeyboardEvent("keydown", { key: k, bubbles: true, cancelable: true, ...init }),
  );
}

function click(el: HTMLElement): void {
  el.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
}

function expectZeroInvokes(): void {
  for (const [name, mock] of Object.entries(ipc)) {
    expect(mock, `ipc ${name} must not be invoked`).not.toHaveBeenCalled();
  }
}

function clearInvokes(): void {
  for (const mock of Object.values(ipc)) mock.mockClear();
}

describe("context menu App wiring", () => {
  let app: { root: HTMLElement; cleanup: () => void };

  afterEach(() => {
    app.cleanup();
    document.body.innerHTML = "";
    vi.unstubAllGlobals();
    vi.clearAllMocks();
  });

  it("keeps dynamic menu and schema focus bindings free of Svelte warnings", async () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    try {
      stubFetch(() => Promise.resolve({ ok: false }));
      app = mountApp();
      await settle();

      const file = app.root.querySelector<HTMLButtonElement>("[role='menubar'] button")!;
      file.focus();
      key(file, "Enter");
      await flush();
      const firstAction = app.root.querySelector<HTMLLIElement>("[role='menu'] [role='menuitem']")!;
      expect(document.activeElement).toBe(firstAction);
      key(firstAction, "Escape");
      await flush();
      expect(document.activeElement).toBe(file);

      await connectSession();
      const object = objectTreeItem("synthetic_events")!;
      object.focus();
      key(object, "ArrowRight");
      await flush();
      key(object, "ArrowRight");
      const column = object.querySelector<HTMLLIElement>("[role='group'] [role='treeitem']")!;
      expect(document.activeElement).toBe(column);
      key(column, "ArrowLeft");
      expect(document.activeElement).toBe(object);

      key(object, "F10", { shiftKey: true });
      await flush();
      expect(document.activeElement).toBe(menuItems()[0]);
      key(menuItems()[0], "Escape");
      await flush();
      expect(document.activeElement).toBe(object);
      const bindingWarnings = warn.mock.calls
        .map(([message]) => String(message))
        .filter((message) => message.includes("binding_property_non_reactive"));
      expect(bindingWarnings).toEqual([]);
    } finally {
      warn.mockRestore();
    }
  });

  it("right-click on an object treeitem opens the target-named menu with ZERO fetch/invoke", async () => {
    const fetchMock = stubFetch(() => Promise.resolve({ ok: false }));
    app = mountApp();
    await settle();
    await connectSession();
    clearInvokes();
    const fetchesBefore = fetchMock.mock.calls.length;

    const item = objectTreeItem("synthetic_events");
    expect(item).toBeTruthy();
    rightClick(objectRow("synthetic_events"));
    await flush();

    const menu = contextMenu();
    expect(menu, "object context menu must open").not.toBeNull();
    expect(menu!.getAttribute("aria-label")).toBe("Actions for table synthetic_events");
    const labels = menuItems().map((li) => li.textContent ?? "");
    expect(labels[0]).toContain("Open object");
    expect(labels[1]).toContain("Copy object name");
    expect(labels[2]).toContain("Refresh metadata");
    expect(menuItems()).toHaveLength(3);
    expect(menuItem("Copy definition")).toBeNull();
    expect(menuItems()[0].getAttribute("aria-disabled")).toBe("false");

    expectZeroInvokes();
    expect(fetchMock, "no fetch beyond the startup probe").toHaveBeenCalledTimes(fetchesBefore);
    expect(document.activeElement).toBe(menuItems()[0]);
    key(document.activeElement as HTMLElement, "Escape");
    await flush();
    expect(contextMenu()).toBeNull();
  });

  it("Shift+F10 and the ContextMenu key on a focused treeitem open the anchored menu", async () => {
    stubFetch(() => Promise.resolve({ ok: false }));
    app = mountApp();
    await settle();
    await connectSession();
    clearInvokes();

    // Move focus the way the app does (roving tabindex stays in sync).
    const first = objectTreeItem("synthetic_events")!;
    first.focus();
    key(first, "ArrowDown");
    await flush();
    const item = objectTreeItem("synthetic_invoices")!;
    expect(document.activeElement).toBe(item);

    key(item, "F10", { shiftKey: true });
    await flush();
    expect(contextMenu()?.getAttribute("aria-label")).toBe("Actions for view synthetic_invoices");
    expectZeroInvokes();

    key(document.activeElement as HTMLElement, "Escape");
    await flush();
    expect(contextMenu()).toBeNull();
    expect(document.activeElement).toBe(item);

    key(item, "ContextMenu");
    await flush();
    expect(contextMenu(), "ContextMenu key must open too").not.toBeNull();
    expect(contextMenu()?.getAttribute("aria-label")).toBe("Actions for view synthetic_invoices");
    expectZeroInvokes();
    key(document.activeElement as HTMLElement, "Escape");
    await flush();
  });

  it("object.open from the context menu changes the tree selection", async () => {
    stubFetch(() => Promise.resolve({ ok: false }));
    app = mountApp();
    await settle();
    await connectSession();
    await selectFirstObject();
    expect(objectTreeItem("synthetic_events")!.getAttribute("aria-selected")).toBe("true");
    clearInvokes();

    rightClick(objectRow("synthetic_invoices"));
    await flush();
    click(menuItem("Open object")!);
    await flush();

    expect(objectTreeItem("synthetic_invoices")!.getAttribute("aria-selected")).toBe("true");
    expect(objectTreeItem("synthetic_events")!.getAttribute("aria-selected")).toBe("false");
    expect(contextMenu(), "menu closes after executing an item").toBeNull();
    expect(ipc.browsePage).toHaveBeenCalledTimes(1);
    expect(ipc.browsePage).toHaveBeenCalledWith(
      SYNTHETIC_SESSION.session_id,
      "synthetic_invoices",
      null,
      null,
      null,
      null,
      0,
      expect.any(Number),
    );
    expect(document.querySelector("[role='tab'][aria-selected='true']")?.textContent).toContain(
      "Browse",
    );
  });

  it("db.refresh_metadata triggers EXACTLY one discover on invocation; none on open/navigate", async () => {
    stubFetch(() => Promise.resolve({ ok: false }));
    app = mountApp();
    await settle();
    await connectSession();
    expect(ipc.discover).toHaveBeenCalledTimes(1);
    clearInvokes();

    rightClick(objectRow("synthetic_events"));
    await flush();
    key(document.activeElement as HTMLElement, "ArrowDown");
    await flush();
    key(document.activeElement as HTMLElement, "ArrowUp");
    await flush();
    expect(ipc.discover, "opening/navigating must not discover").toHaveBeenCalledTimes(0);

    click(menuItem("Refresh metadata")!);
    await settle();
    expect(ipc.discover, "invocation must discover exactly once").toHaveBeenCalledTimes(1);
    expect(ipc.discover).toHaveBeenCalledWith("synthetic-session");
    expect(contextMenu()).toBeNull();
  });

  it("object.copy_qualified_name copies the cached name renderer-locally with ZERO invokes", async () => {
    stubFetch(() => Promise.resolve({ ok: false }));
    clipboard.copyText.mockImplementation(() => Promise.resolve(true));
    app = mountApp();
    await settle();
    await connectSession();
    clearInvokes();

    rightClick(objectRow("synthetic_events"));
    await flush();
    click(menuItem("Copy object name")!);
    await settle();

    expect(clipboard.copyText).toHaveBeenCalledTimes(1);
    expect(clipboard.copyText).toHaveBeenCalledWith("synthetic_events");
    expectZeroInvokes();
    expect(document.querySelector(".statusbar [role='status']")?.textContent).toBe("Copied.");
  });

  it("both-fail copy surfaces the honest failure status", async () => {
    stubFetch(() => Promise.resolve({ ok: false }));
    clipboard.copyText.mockImplementation(() => Promise.resolve(false));
    app = mountApp();
    await settle();
    await connectSession();
    clearInvokes();

    rightClick(objectRow("synthetic_events"));
    await flush();
    click(menuItem("Copy object name")!);
    await settle();

    expect(clipboard.copyText).toHaveBeenCalledTimes(1);
    expect(document.querySelector(".statusbar [role='status']")?.textContent).toBe("Copy failed.");
    expectZeroInvokes();
  });

  it("grid-cell right-click opens the grid menu; edit.copy copies the display text with ZERO invokes", async () => {
    stubFetch(() => Promise.resolve({ ok: false }));
    clipboard.copyText.mockImplementation(() => Promise.resolve(true));
    app = mountApp();
    await settle();
    await connectSession();
    await selectFirstObject();
    await runQuery();
    expect(gridCells()).toHaveLength(2);
    clearInvokes();

    rightClick(gridCells()[0]);
    await flush();
    const menu = contextMenu();
    expect(menu, "grid context menu must open").not.toBeNull();
    expect(menu!.getAttribute("aria-label")).toBe("Actions for results grid cell");

    const copyItem = menuItem("Copy");
    expect(copyItem).toBeTruthy();
    expect(copyItem!.getAttribute("aria-disabled")).toBe("false");
    expect(menuItem("Export query SQL")!.getAttribute("aria-disabled")).toBe("false");
    expect(menuItem("Select all")).toBeNull();

    click(copyItem!);
    await settle();
    expect(clipboard.copyText).toHaveBeenCalledTimes(1);
    expect(clipboard.copyText).toHaveBeenCalledWith("alpha");
    expectZeroInvokes();
    expect(contextMenu()).toBeNull();
  });

  it("Shift+F10 on a focused grid cell opens the grid menu", async () => {
    stubFetch(() => Promise.resolve({ ok: false }));
    app = mountApp();
    await settle();
    await connectSession();
    await selectFirstObject();
    await runQuery();
    clearInvokes();

    const header = document.querySelector<HTMLTableCellElement>("[role='columnheader']");
    header!.focus();
    key(header!, "ArrowDown");
    await flush();
    const cell = gridCells()[0];
    expect(document.activeElement).toBe(cell);

    key(cell, "F10", { shiftKey: true });
    await flush();
    expect(contextMenu()).not.toBeNull();
    expectZeroInvokes();
    key(document.activeElement as HTMLElement, "Escape");
    await flush();
    expect(document.activeElement).toBe(cell);
  });

  it("the menu does NOT open on column children, grid headers, or empty areas", async () => {
    stubFetch(() => Promise.resolve({ ok: false }));
    app = mountApp();
    await settle();
    await connectSession();

    const expand =
      objectTreeItem("synthetic_events")!.querySelector<HTMLButtonElement>("button.expand");
    click(expand!);
    await flush();
    const column = Array.from(document.querySelectorAll<HTMLLIElement>("[role='treeitem']")).find(
      (li) => li.textContent?.includes("id"),
    );
    expect(column, "column leaf must render").toBeTruthy();
    rightClick(column!);
    await flush();
    expect(contextMenu()).toBeNull();

    const sidebarTitle = document.querySelector<HTMLElement>(".sidebar .title");
    rightClick(sidebarTitle!);
    await flush();
    expect(contextMenu()).toBeNull();

    const resultsArea = document.querySelector<HTMLElement>(".results");
    expect(resultsArea).toBeTruthy();
    rightClick(resultsArea!);
    await flush();
    expect(contextMenu(), "no result yet — nothing to act on").toBeNull();

    await selectFirstObject();
    await runQuery();
    const header = document.querySelector<HTMLTableCellElement>("[role='columnheader']");
    rightClick(header!);
    await flush();
    expect(contextMenu(), "header cells carry no context menu").toBeNull();
  });

  it("outside click closes the menu and restores focus to the trigger", async () => {
    stubFetch(() => Promise.resolve({ ok: false }));
    app = mountApp();
    await settle();
    await connectSession();

    const item = objectTreeItem("synthetic_events")!;
    rightClick(objectRow("synthetic_events"));
    await flush();
    expect(contextMenu()).not.toBeNull();

    window.dispatchEvent(new MouseEvent("pointerdown", { bubbles: true, cancelable: true }));
    await flush();
    expect(contextMenu()).toBeNull();
    expect(document.activeElement).toBe(item);
  });

  it("window blur closes the open context menu", async () => {
    stubFetch(() => Promise.resolve({ ok: false }));
    app = mountApp();
    await settle();
    await connectSession();

    rightClick(objectRow("synthetic_events"));
    await flush();
    expect(contextMenu()).not.toBeNull();
    window.dispatchEvent(new Event("blur"));
    await flush();
    expect(contextMenu()).toBeNull();
  });

  it("global accelerators stay inert while a context menu is open (F1 / Mod+K / F6)", async () => {
    stubFetch(() => Promise.resolve({ ok: false }));
    app = mountApp();
    await settle();
    await connectSession();
    clearInvokes();

    rightClick(objectRow("synthetic_events"));
    await flush();
    const menu = contextMenu();
    expect(menu).not.toBeNull();
    const focusedItem = document.activeElement as HTMLLIElement;
    expect(menu!.contains(focusedItem)).toBe(true);

    // Dispatched on the focused menu item so they must bubble past the
    // component's stopPropagation guard; the App-level early return is the
    // second guard. Either guard removed -> this test fails.
    key(focusedItem, "F1");
    key(focusedItem, "k", { metaKey: true });
    key(focusedItem, "F6");
    await flush();

    expect(ipc.openHelp, "F1 must not open help under an open context menu").not.toHaveBeenCalled();
    expect(
      document.querySelector("[role='dialog'][aria-label='Command palette']"),
      "Mod+K must not open the palette under an open context menu",
    ).toBeNull();
    expect(contextMenu(), "F6 must not dismiss the context menu").not.toBeNull();
    expect(document.activeElement).toBe(focusedItem);

    key(focusedItem, "Escape");
    await flush();
    expect(contextMenu()).toBeNull();
  });

  it("disconnect clears the tree and the cache: no stale object menu can open", async () => {
    stubFetch(() => Promise.resolve({ ok: false }));
    app = mountApp();
    await settle();
    await connectSession();
    await selectFirstObject();
    expect(document.querySelectorAll("[role='treeitem']").length).toBeGreaterThan(0);

    const disconnect = Array.from(document.querySelectorAll<HTMLButtonElement>("button")).find(
      (b) => b.textContent === "Disconnect",
    );
    disconnect!.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    await settle();

    expect(document.querySelectorAll("[role='treeitem']").length).toBe(0);
    expect(document.querySelectorAll("td[role='gridcell']").length).toBe(0);
    expect(contextMenu()).toBeNull();
    const sidebar = document.querySelector(".sidebar");
    expect(sidebar).toBeNull();
  });
});

describe("context menu no-fork (shared availability evaluator)", () => {
  afterEach(() => {
    document.body.innerHTML = "";
  });

  it("object.* disabled reasons render VERBATIM from live availability() in every disconnected/unselected context", async () => {
    document.body.innerHTML = "";
    const contexts: AvailabilityContext[] = [
      {
        connected: false,
        hasActiveOperation: false,
        helpInstalled: false,
        hasSelectedObject: false,
        copyTargetAvailable: false,
        contextMenuTargetAvailable: false,
      },
      {
        connected: false,
        hasActiveOperation: false,
        helpInstalled: false,
        hasSelectedObject: true,
        copyTargetAvailable: false,
        contextMenuTargetAvailable: false,
      },
      {
        connected: true,
        hasActiveOperation: false,
        helpInstalled: false,
        hasSelectedObject: false,
        copyTargetAvailable: false,
        contextMenuTargetAvailable: false,
      },
    ];
    for (const ctx of contexts) {
      const items: ContextMenuItem[] = [
        "object.open",
        "object.copy_qualified_name",
        "object.copy_definition",
        "db.refresh_metadata",
        "edit.copy",
      ].map((id) => ({
        id,
        label: id,
        state: availability(id, ctx),
      }));
      const root = document.createElement("div");
      document.body.appendChild(root);
      const instance = mount(ContextMenu, {
        target: root,
        props: {
          items,
          label: "Actions for table synthetic_events",
          position: null,
          anchor: null,
          onCommand: () => {},
          onClose: () => {},
        },
      });
      try {
        await flush();
        const rendered = Array.from(
          document.querySelectorAll<HTMLLIElement>("li[role='menuitem']"),
        );
        expect(rendered).toHaveLength(items.length);
        for (let i = 0; i < items.length; i++) {
          const expected = availability(items[i].id, ctx);
          expect(rendered[i].getAttribute("aria-disabled")).toBe(
            expected.enabled ? "false" : "true",
          );
          if (!expected.enabled) {
            expect(
              rendered[i].querySelector(".reason")?.textContent,
              `${items[i].id} reason must verbatim-match availability()`,
            ).toBe(expected.reason);
          }
        }
      } finally {
        unmount(instance);
        root.remove();
        document.body.innerHTML = "";
      }
    }
  });
});

describe("view.context_menu dispatch (SPRINT-027)", () => {
  let app: { root: HTMLElement; cleanup: () => void };

  afterEach(() => {
    app.cleanup();
    document.body.innerHTML = "";
    vi.unstubAllGlobals();
    vi.clearAllMocks();
  });

  function menuSnapshot(): { label: string; items: string[] } {
    const menu = contextMenu();
    expect(menu, "context menu must be open").not.toBeNull();
    return {
      label: menu!.getAttribute("aria-label") ?? "",
      items: menuItems().map(
        (li) =>
          `${(li.textContent ?? "").replace(/\s+/g, " ").trim()}|${li.getAttribute("aria-disabled") ?? ""}`,
      ),
    };
  }

  function viewMenuItem(): HTMLLIElement | null {
    return (
      Array.from(
        document.querySelectorAll<HTMLLIElement>(
          "ul[role='menu'][aria-label='View'] li[role='menuitem']",
        ),
      ).find((li) => li.textContent?.includes("Context menu")) ?? null
    );
  }

  async function openViewMenu(): Promise<void> {
    const trigger = Array.from(
      document.querySelectorAll<HTMLButtonElement>("[role='menubar'] button"),
    ).find((b) => b.textContent === "View");
    expect(trigger, "View menu trigger must render").toBeTruthy();
    click(trigger!);
    await flush();
    expect(viewMenuItem(), "View popup must render").toBeTruthy();
  }

  async function invokeViewContextMenu(): Promise<void> {
    await openViewMenu();
    click(viewMenuItem()!);
    await flush();
  }

  async function focusFirstGridCell(): Promise<HTMLTableCellElement> {
    const header = document.querySelector<HTMLTableCellElement>("[role='columnheader']");
    expect(header, "results header must render").toBeTruthy();
    header!.focus();
    key(header!, "ArrowDown");
    await flush();
    const cell = gridCells()[0];
    expect(document.activeElement).toBe(cell);
    return cell;
  }

  it("View-menu dispatch opens the OBJECT menu for the focused treeitem — items identical to Shift+F10", async () => {
    stubFetch(() => Promise.resolve({ ok: false }));
    app = mountApp();
    await settle();
    await connectSession();
    clearInvokes();

    const first = objectTreeItem("synthetic_events")!;
    first.focus();
    key(first, "ArrowDown");
    await flush();
    const item = objectTreeItem("synthetic_invoices")!;
    expect(document.activeElement).toBe(item);

    key(item, "F10", { shiftKey: true });
    await flush();
    const accelerator = menuSnapshot();
    key(document.activeElement as HTMLElement, "Escape");
    await flush();
    expect(contextMenu()).toBeNull();

    await invokeViewContextMenu();
    const dispatched = menuSnapshot();
    expect(dispatched.label).toBe("Actions for view synthetic_invoices");
    expect(dispatched.items).toEqual(accelerator.items);
    expect(dispatched.items).toHaveLength(3);
    expect(dispatched.items[0]).toContain("Open object");
    expectZeroInvokes();
    key(document.activeElement as HTMLElement, "Escape");
    await flush();
    expect(contextMenu()).toBeNull();
  });

  it("View-menu dispatch opens the GRID menu when focus is in the results grid — items identical to Shift+F10", async () => {
    stubFetch(() => Promise.resolve({ ok: false }));
    app = mountApp();
    await settle();
    await connectSession();
    await selectFirstObject();
    await runQuery();
    clearInvokes();

    const cell = await focusFirstGridCell();

    key(cell, "F10", { shiftKey: true });
    await flush();
    const accelerator = menuSnapshot();
    key(document.activeElement as HTMLElement, "Escape");
    await flush();
    expect(contextMenu()).toBeNull();

    await invokeViewContextMenu();
    const dispatched = menuSnapshot();
    expect(dispatched.label).toBe("Actions for results grid cell");
    expect(dispatched.items).toEqual(accelerator.items);
    // SPRINT-029: the three labelled value-copy rows sit alongside edit.copy
    // (enabled here — the focused cell is the copy target). SPRINT-030 adds
    // `data.inspect_value` after the copy rows (same shared gate, so also
    // enabled on the focused cell).
    expect(dispatched.items).toHaveLength(6);
    expect(dispatched.items[0]).toContain("Copy|false");
    expect(dispatched.items[1]).toContain("Copy display value|false");
    expect(dispatched.items[2]).toContain("Copy raw value|false");
    expect(dispatched.items[3]).toContain("Copy typed value|false");
    expect(dispatched.items[4]).toContain("Inspect value|false");
    expect(dispatched.items[5]).toContain("Export query SQL");
    expectZeroInvokes();
    key(document.activeElement as HTMLElement, "Escape");
    await flush();
    expect(contextMenu()).toBeNull();
  });

  it("palette dispatch opens the OBJECT menu — the palette is transparent to focus tracking", async () => {
    stubFetch(() => Promise.resolve({ ok: false }));
    app = mountApp();
    await settle();
    await connectSession();
    clearInvokes();

    const item = objectTreeItem("synthetic_events")!;
    item.focus();
    await flush();

    key(item, "k", { metaKey: true });
    await flush();
    const input = document.querySelector<HTMLInputElement>(
      "[role='dialog'][aria-label='Command palette'] input",
    );
    expect(input, "palette must open over the focused target").toBeTruthy();
    input!.value = "context menu";
    input!.dispatchEvent(new Event("input", { bubbles: true }));
    await flush();
    key(input!, "Enter");
    await flush();

    const menu = contextMenu();
    expect(menu, "palette dispatch must open the object menu").not.toBeNull();
    expect(menu!.getAttribute("aria-label")).toBe("Actions for table synthetic_events");
    expectZeroInvokes();

    key(document.activeElement as HTMLElement, "Escape");
    await flush();
    expect(contextMenu()).toBeNull();
    expect(document.activeElement).toBe(item);
  });

  it("editor focus is not a menu target: the View item is disabled with the exact reason and inert", async () => {
    stubFetch(() => Promise.resolve({ ok: false }));
    app = mountApp();
    await settle();
    await connectSession();
    // Select an object first: a selection alone (or a stale copy target)
    // must NOT satisfy this command — only real focus on a target does.
    await selectFirstObject();
    clearInvokes();

    const textarea = document.querySelector<HTMLTextAreaElement>("textarea.sql");
    expect(textarea).toBeTruthy();
    textarea!.focus();
    await flush();

    await openViewMenu();
    const entry = viewMenuItem()!;
    expect(entry.getAttribute("aria-disabled")).toBe("true");
    expect(entry.querySelector(".reason")?.textContent).toBe(
      "Focus an object or result cell first.",
    );
    click(entry);
    await flush();
    expect(contextMenu()).toBeNull();
    expect(document.querySelector(".statusbar [role='status']")).toBeNull();
    expect(document.querySelector("[role='alert']")).toBeNull();
    expectZeroInvokes();
  });

  it("focused column leaf is not a menu target: entry disabled with the exact reason (F1)", async () => {
    stubFetch(() => Promise.resolve({ ok: false }));
    app = mountApp();
    await settle();
    await connectSession();
    clearInvokes();

    // Enter the columns subtree with the tree's own keys: ArrowRight
    // expands the object, ArrowRight again focuses the first column leaf
    // (a DOM descendant of the object row that carries the target flag).
    const obj = objectTreeItem("synthetic_events")!;
    obj.focus();
    key(obj, "ArrowRight");
    await flush();
    key(obj, "ArrowRight");
    await flush();
    const leaf = document.querySelector<HTMLLIElement>("ul.columns li[role='treeitem']");
    expect(leaf, "column leaf must render").toBeTruthy();
    expect(document.activeElement).toBe(leaf);

    await openViewMenu();
    const entry = viewMenuItem()!;
    expect(entry.getAttribute("aria-disabled")).toBe("true");
    expect(entry.querySelector(".reason")?.textContent).toBe(
      "Focus an object or result cell first.",
    );
    click(entry);
    await flush();
    expect(contextMenu()).toBeNull();
    expect(document.querySelector(".statusbar [role='status']")).toBeNull();
    expect(document.querySelector("[role='alert']")).toBeNull();
    expectZeroInvokes();
  });

  it("disables the View menu target when a re-run empties the grid", async () => {
    stubFetch(() => Promise.resolve({ ok: false }));
    app = mountApp();
    await settle();
    await connectSession();
    await selectFirstObject();
    await runQuery();
    await focusFirstGridCell();
    clearInvokes();

    ipc.startQuery.mockImplementationOnce(() => Promise.resolve({ columns: [], rows: [], truncated: false }));
    const run = Array.from(document.querySelectorAll<HTMLButtonElement>("button")).find(
      (b) => b.textContent === "Run",
    );
    run!.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    await settle();
    expect(gridCells(), "grid body must be gone after the empty re-run").toHaveLength(0);

    await openViewMenu();
    const entry = viewMenuItem()!;
    expect(entry.getAttribute("aria-disabled")).toBe("true");
    expect(entry.querySelector(".reason")?.textContent).toBe("Focus an object or result cell first.");
    click(entry);
    await flush();

    expect(contextMenu(), "no menu can open without a real target").toBeNull();
    expect(document.querySelector(".statusbar [role='status']")).toBeNull();
    expect(document.querySelector("[role='alert']")).toBeNull();
  });
});
