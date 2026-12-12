// @vitest-environment happy-dom
//
// SPRINT-026b Activity panel proof: opens hidden by default, toggled by the
// status-strip button / View menu; loads the native history ONCE on open and
// refreshes EVENT-DRIVEN after executed statements (timer spies prove there
// is NO polling); honest kind/outcome/time rows; disconnected gating; Clear
// flows through the registry dispatch behind an inline confirm (cancel =
// zero invokes); non-modal (Escape does not close, status strip stays
// visible).
//
// DOM-level proof over the REAL App shell (Svelte 5 `mount`) with the IPC
// module and `fetch` mocked. Statement text is synthetic.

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
  listHistory: vi.fn(() =>
    Promise.resolve([] as Array<{ sql: string; kind: string; outcome: string; executed_at: number }>),
  ),
  clearHistory: vi.fn(() => Promise.resolve()),
}));

vi.mock("./ipc", () => ipc);

import App from "../App.svelte";
import ActivityPanel from "../components/ActivityPanel.svelte";
import type { ObjectInfo, SessionInfo, StatementReview } from "./ipc";

interface ResponseLike {
  ok: boolean;
}

const RO_SESSION: SessionInfo = {
  session_id: "synthetic-session-ro",
  engine: "sqlite",
  read_only: true,
};

const SYNTHETIC_OBJECTS: ObjectInfo[] = [
  { name: "synthetic_rows", kind: "table", columns: [{ name: "id", type_affinity: "integer" }] },
];

const READ_REVIEW: StatementReview = {
  review_id: null,
  class: "read_only",
  primary_verb: "SELECT",
  multi_statement: false,
  destructive: false,
};

const HISTORY: Array<{ sql: string; kind: string; outcome: string; executed_at: number }> = [
  {
    sql: "SELECT id FROM synthetic_rows",
    kind: "read",
    outcome: "succeeded",
    executed_at: 1770000000,
  },
  {
    sql: "INSERT INTO synthetic_rows(id) VALUES (7)",
    kind: "data_write",
    outcome: "failed",
    executed_at: 1770000100,
  },
];

function flush(): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, 0));
}

async function settle(times = 6): Promise<void> {
  for (let i = 0; i < times; i++) await flush();
}

// Timer-free microtask flush for the no-polling spy scope (a single
// setTimeout(0) from a test helper would trip the spies).
async function microtaskSettle(times = 40): Promise<void> {
  for (let i = 0; i < times; i++) await Promise.resolve();
}

let cleanupFns: Array<() => void> = [];

function mountApp(): HTMLElement {
  vi.stubGlobal(
    "fetch",
    vi.fn(() => Promise.resolve({ ok: false } as ResponseLike)),
  );
  const root = document.createElement("div");
  document.body.appendChild(root);
  const instance = mount(App, { target: root });
  cleanupFns.push(() => {
    unmount(instance);
    root.remove();
  });
  return root;
}

async function connect(): Promise<HTMLElement> {
  const root = mountApp();
  ipc.connectSqlite.mockImplementation(() => Promise.resolve({ status: "connected", session: RO_SESSION }));
  ipc.discover.mockImplementation(() => Promise.resolve({ objects: SYNTHETIC_OBJECTS, truncated: false }));
  ipc.listHistory.mockImplementation(() => Promise.resolve(HISTORY));
  const open = Array.from(document.querySelectorAll<HTMLButtonElement>("button")).find((b) =>
    b.textContent?.includes("Open SQLite Database"),
  );
  expect(open, "connect button must render").toBeTruthy();
  open!.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
  await settle();
  expect(document.querySelector(".workspace"), "workspace renders while connected").toBeTruthy();
  return root;
}

function activityToggle(): HTMLButtonElement {
  const button = document.querySelector<HTMLButtonElement>(".statusbar .activity-toggle");
  expect(button, "status-strip Activity toggle must render").toBeTruthy();
  return button!;
}

async function openPanel(): Promise<void> {
  activityToggle().dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
  await settle();
}

function panel(): HTMLElement | null {
  return document.querySelector<HTMLElement>("section[aria-label='Activity']");
}

function runButton(): HTMLButtonElement {
  const button = Array.from(document.querySelectorAll<HTMLButtonElement>("button")).find(
    (b) => b.textContent === "Run",
  );
  expect(button, "run button must render").toBeTruthy();
  return button!;
}

async function openViewMenu(): Promise<HTMLLIElement[]> {
  const triggers = Array.from(
    document.querySelectorAll<HTMLButtonElement>("[role='menuitem'][aria-haspopup]"),
  );
  expect(triggers[5]?.textContent).toBe("View");
  triggers[5].dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
  await flush();
  return Array.from(document.querySelectorAll<HTMLLIElement>("ul[role='menu'] li[role='menuitem']"));
}

afterEach(() => {
  for (const fn of cleanupFns.splice(0)) fn();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  vi.clearAllMocks();
  document.body.innerHTML = "";
});

describe("activity panel visibility + toggle surfaces", () => {
  it("hidden by default; the status-strip toggle flips aria-pressed and opens the panel", async () => {
    await connect();
    expect(panel(), "panel hidden by default").toBeNull();
    const toggle = activityToggle();
    expect(toggle.getAttribute("aria-pressed")).toBe("false");

    await openPanel();
    expect(panel()).not.toBeNull();
    expect(activityToggle().getAttribute("aria-pressed")).toBe("true");

    activityToggle().dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    await settle();
    expect(panel(), "toggle closes the panel").toBeNull();
    expect(activityToggle().getAttribute("aria-pressed")).toBe("false");
  });

  it("View menu item 'Toggle activity' routes the same toggle (shared dispatch)", async () => {
    await connect();
    const items = await openViewMenu();
    const item = items.find((li) => li.textContent?.includes("Toggle activity"))!;
    expect(item, "View → Toggle activity item must render").toBeTruthy();
    expect(item.getAttribute("aria-disabled")).toBe("false");
    item.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    await settle();
    expect(panel()).not.toBeNull();
    expect(activityToggle().getAttribute("aria-pressed")).toBe("true");
  });

  it("non-modal: focus moves in on open, Escape does NOT close, status strip stays visible", async () => {
    await connect();
    await openPanel();
    const region = panel()!;
    await settle();
    expect(
      region.contains(document.activeElement) || document.activeElement === region,
      "focus moves into the panel on open",
    ).toBe(true);

    region.dispatchEvent(
      new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }),
    );
    await settle();
    expect(panel(), "Escape must not close the non-modal panel").not.toBeNull();
    expect(document.querySelector(".statusbar"), "status strip never covered").not.toBeNull();
    expect(activityToggle()).not.toBeNull();
  });
});

describe("activity list content + event-driven refresh (no polling)", () => {
  it("loads ONCE on open via listHistory(100) and renders honest rows", async () => {
    await connect();
    await openPanel();

    expect(ipc.listHistory).toHaveBeenCalledTimes(1);
    expect(ipc.listHistory).toHaveBeenCalledWith(100);

    const rows = Array.from(panel()!.querySelectorAll(".activity-row"));
    expect(rows).toHaveLength(2);
    const sqlSpans = Array.from(panel()!.querySelectorAll(".sql"));
    expect(sqlSpans[0]?.textContent).toBe("SELECT id FROM synthetic_rows");
    expect(sqlSpans[0]?.getAttribute("title")).toBe("SELECT id FROM synthetic_rows");
    const chips = Array.from(panel()!.querySelectorAll(".chip"));
    expect(chips[0]?.textContent?.trim()).toBe("read");
    expect(chips[1]?.textContent?.trim()).toBe("data write");
    const outcomes = Array.from(panel()!.querySelectorAll(".outcome"));
    expect(outcomes[0]?.getAttribute("data-outcome")).toBe("succeeded");
    expect(outcomes[1]?.getAttribute("data-outcome")).toBe("failed");
    for (const time of Array.from(panel()!.querySelectorAll(".time"))) {
      expect(time.textContent?.length ?? 0).toBeGreaterThan(0);
    }
  });

  it("stays at ONE load while open: time passing alone re-fetches nothing", async () => {
    await connect();
    await openPanel();
    for (let i = 0; i < 12; i++) await flush();
    expect(ipc.listHistory, "no polling: still exactly the one open load").toHaveBeenCalledTimes(
      1,
    );
  });

  it("refreshes EVENT-DRIVEN after an executed statement; timer spies prove no polling", async () => {
    await connect();
    ipc.reviewStatement.mockImplementation(() => Promise.resolve(READ_REVIEW));
    ipc.startQuery.mockImplementation(() =>
      Promise.resolve({
        columns: ["id"],
        rows: [
          [
            {
              kind: "integer",
              value: { digits: "1", bits: 64, signed: true },
            },
          ],
        ],
        truncated: false,
      }),
    );

    const setTimeoutSpy = vi.spyOn(window, "setTimeout");
    const setIntervalSpy = vi.spyOn(window, "setInterval");
    try {
      // Open the panel via the toggle button with microtask-only settling:
      // every timer call in this scope would be polling by construction.
      activityToggle().dispatchEvent(
        new MouseEvent("click", { bubbles: true, cancelable: true }),
      );
      await microtaskSettle();
      expect(panel(), "panel opens inside the spy scope").not.toBeNull();

      // The editor stays EMPTY: no typing here, so no draft-debounce timer
      // exists anywhere — every timer call would be polling.
      runButton().dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
      await microtaskSettle();

      expect(ipc.startQuery).toHaveBeenCalledTimes(1);
      expect(ipc.listHistory).toHaveBeenCalledTimes(2);
      expect(
        setIntervalSpy,
        "polling is forbidden — no interval may ever be scheduled",
      ).not.toHaveBeenCalled();
      expect(
        setTimeoutSpy,
        "no timer may be scheduled by the panel open/refresh path",
      ).not.toHaveBeenCalled();
    } finally {
      setTimeoutSpy.mockRestore();
      setIntervalSpy.mockRestore();
    }
  });

  it("empty state is honest: 'No activity yet.'", async () => {
    await connect();
    ipc.listHistory.mockImplementation(() => Promise.resolve([]));
    await openPanel();
    expect(panel()!.textContent).toContain("No activity yet.");
  });

  it("a failed list load says the list is unavailable (never a fake empty state)", async () => {
    await connect();
    ipc.listHistory.mockImplementation(() =>
      Promise.reject(
        "local state unavailable: the local metadata store could not be opened; preferences, drafts, and history persistence are disabled (sessions and queries are unaffected)",
      ),
    );
    await openPanel();
    expect(panel()!.textContent).toContain("Activity list is unavailable right now.");
    expect(panel()!.textContent).not.toContain("No activity yet.");
  });
});

describe("clear flow (registry dispatch behind an inline confirm)", () => {
  async function openConfirm(): Promise<Element> {
    await connect();
    await openPanel();
    const clear = Array.from(panel()!.querySelectorAll<HTMLButtonElement>("button")).find((b) =>
      b.textContent?.includes("Clear"),
    )!;
    expect(clear, "Clear… button must render").toBeTruthy();
    clear.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    await flush();
    const confirm = panel()!.querySelector(".confirm")!;
    expect(confirm?.textContent).toContain("Clear all activity?");
    return confirm;
  }

  it("Cancel dismisses the confirm with ZERO clearHistory invokes", async () => {
    const confirm = await openConfirm();
    const cancel = Array.from(confirm.querySelectorAll<HTMLButtonElement>("button")).find(
      (b) => b.textContent === "Cancel",
    )!;
    cancel.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    await settle();

    expect(ipc.clearHistory).not.toHaveBeenCalled();
    expect(panel()!.querySelector(".confirm")).toBeNull();
  });

  it("Escape cancels the confirm (never clears, never closes the panel)", async () => {
    await openConfirm();
    panel()!.dispatchEvent(
      new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }),
    );
    await settle();

    expect(ipc.clearHistory).not.toHaveBeenCalled();
    expect(panel()!.querySelector(".confirm")).toBeNull();
    expect(panel(), "the panel itself stays open").not.toBeNull();
  });

  it("Clear dispatches activity.clear_history once, refreshes, and shows the honest status", async () => {
    const confirm = await openConfirm();
    ipc.listHistory.mockClear();
    ipc.listHistory.mockImplementation(() => Promise.resolve([]));

    const clear = Array.from(confirm.querySelectorAll<HTMLButtonElement>("button")).find(
      (b) => b.textContent === "Clear",
    )!;
    clear.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    await settle();

    expect(ipc.clearHistory).toHaveBeenCalledTimes(1);
    expect(ipc.clearHistory).toHaveBeenCalledWith();
    expect(
      document.querySelector(".statusbar .status")?.textContent,
      "honest transient status",
    ).toBe("Activity cleared.");
    expect(ipc.listHistory, "the list refreshes after the clear").toHaveBeenCalledTimes(1);
    expect(panel()!.textContent).toContain("No activity yet.");
  });
});

describe("disconnected gating", () => {
  it("the panel component shows the honest gated message and invokes nothing", async () => {
    const root = document.createElement("div");
    document.body.appendChild(root);
    const instance = mount(ActivityPanel, {
      target: root,
      props: { open: true, connected: false, historyVersion: 0 },
    });
    cleanupFns.push(() => {
      unmount(instance);
      root.remove();
    });
    await settle();

    expect(root.textContent).toContain("Connect to a database to see activity.");
    expect(ipc.listHistory).not.toHaveBeenCalled();
  });

  it("View menu + status strip: no toggle while disconnected (the workspace is absent)", async () => {
    mountApp();
    await settle();
    expect(document.querySelector(".workspace")).toBeNull();
    expect(document.querySelector(".statusbar .activity-toggle")).toBeNull();
  });
});
