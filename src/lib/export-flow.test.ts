// @vitest-environment happy-dom
// SPRINT-024 H2/H3 renderer-flow proof: the export path never transmits a
// filesystem path (the native save dialog owns the target; a cancel is the
// distinct non-error outcome), and Disconnect closes the NATIVE session with
// UI state clearing only on the native success result.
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
import type { ObjectInfo, SessionInfo } from "./ipc";
import type { DbValue as DbValueType } from "./dbvalue";

interface ResponseLike {
  ok: boolean;
}

const SYNTHETIC_SESSION: SessionInfo = {
  session_id: "synthetic-session-1",
  engine: "sqlite",
  read_only: true,
};

const SYNTHETIC_OBJECTS: ObjectInfo[] = [
  { name: "synthetic_rows", kind: "table", columns: [{ name: "id", type_affinity: "integer" }] },
];

const SYNTHETIC_ROWS: DbValueType[][] = [
  [{ kind: "integer", value: { digits: "1", bits: 64, signed: true } }],
];

function flush(): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, 0));
}

async function settle(times = 5): Promise<void> {
  for (let i = 0; i < times; i++) await flush();
}

let cleanupFns: Array<() => void> = [];

async function bootConnected(): Promise<HTMLElement> {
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
  ipc.connectSqlite.mockImplementation(() => Promise.resolve({ status: "connected", session: SYNTHETIC_SESSION }));
  ipc.discover.mockImplementation(() => Promise.resolve({ objects: SYNTHETIC_OBJECTS, truncated: false }));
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
      rows: [],
      page: 0,
      page_size: 100,
      truncated: false,
      paging: "unstable",
      total_known: false,
    }),
  );
  const open = Array.from(document.querySelectorAll<HTMLButtonElement>("button")).find((b) =>
    b.textContent?.includes("Open SQLite Database"),
  );
  expect(open, "connect button must render").toBeTruthy();
  open!.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
  await settle();
  const run = Array.from(document.querySelectorAll<HTMLButtonElement>("button")).find((b) =>
    b.textContent === "Run",
  );
  expect(run, "run button must render after connect").toBeTruthy();
  run!.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
  await settle();
  return root;
}

function exportButton(root: HTMLElement): HTMLButtonElement {
  const button = Array.from(root.querySelectorAll<HTMLButtonElement>("button")).find(
    (b) => b.textContent === "Export query SQL",
  );
  expect(button, "export button must render").toBeTruthy();
  return button!;
}

function statusOrExportText(root: HTMLElement): string {
  return (
    root.querySelector(".export-msg")?.textContent?.trim() ??
    root.querySelector(".status")?.textContent?.trim() ??
    ""
  );
}

function operationAnnouncement(root: HTMLElement): HTMLElement | null {
  return root.querySelector("[aria-live='polite'][aria-atomic='true']");
}

afterEach(() => {
  for (const fn of cleanupFns.splice(0)) fn();
  vi.unstubAllGlobals();
  vi.clearAllMocks();
});

describe("native-bound export flow (SPRINT-024 H2)", () => {
  it("invokes export_query WITHOUT any path and renders the cancel outcome as non-error", async () => {
    const root = await bootConnected();
    const announcement = operationAnnouncement(root);
    ipc.exportQuery.mockImplementation(() =>
      Promise.resolve({ status: "cancelled" }),
    );

    exportButton(root).dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    await settle();

    expect(ipc.exportQuery).toHaveBeenCalledTimes(1);
    const args = ipc.exportQuery.mock.calls[0] as unknown[];
    expect(args, "export receives a request ID and no path").toEqual([
      SYNTHETIC_SESSION.session_id, expect.any(String), "Csv", expect.any(Number),
    ]);
    expect(
      JSON.stringify(args),
      "no filesystem path may cross the boundary",
    ).not.toContain(".csv");
    expect(statusOrExportText(root)).toBe("Export cancelled.");
    expect(announcement?.textContent).toBe("Export cancelled.");
    expect(operationAnnouncement(root)).toBe(announcement);
    expect(root.querySelector(".query-panel [aria-live]")).toBeNull();
    expect(root.querySelector(".error"), "a cancel is not an error").toBeNull();
  });

  it("renders the completed summary without a path echo", async () => {
    const root = await bootConnected();
    const announcement = operationAnnouncement(root);
    // The exact shape the Rust enum emits (serde internally-tagged):
    // {"status":"completed","summary":{...}} — NOT flattened.
    const completed = {
      status: "completed",
      summary: { rows_written: 7, bytes_written: 513, format: "Csv", truncated: false },
    };
    ipc.exportQuery.mockResolvedValueOnce(completed);

    exportButton(root).dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    await settle();

    const text = root.querySelector(".export-msg")?.textContent ?? "";
    // Discriminating exact match: the numbers must come from INSIDE
    // `summary` — a component reading top-level fields again would render
    // "undefined" here and fail.
    expect(text).toBe("Exported 7 rows (513 bytes).");
    expect(text, "the renderer never learns the target path").not.toContain("/");
    expect(announcement?.textContent).toBe(text);

    let finish!: (outcome: typeof completed) => void;
    ipc.exportQuery.mockReturnValueOnce(
      new Promise((resolve) => {
        finish = resolve;
      }),
    );
    exportButton(root).click();
    await settle();
    expect(announcement?.textContent).toBe("");
    finish(completed);
    await settle();
    expect(operationAnnouncement(root)).toBe(announcement);
    expect(announcement?.textContent).toBe(text);
  });

  it("does not announce malformed export counts as text", async () => {
    const root = await bootConnected();
    ipc.exportQuery.mockResolvedValueOnce({
      status: "completed",
      summary: { rows_written: "synthetic private data", bytes_written: 513 },
    });
    exportButton(root).click();
    await settle();
    expect(operationAnnouncement(root)?.textContent).toBe("Export completed.");
  });

  it("keeps the replacement session status when a previous export finishes", async () => {
    const root = await bootConnected();
    let finish!: () => void;
    ipc.exportQuery.mockImplementationOnce(async () => {
      await new Promise<void>((resolve) => {
        finish = resolve;
      });
      return { status: "completed", summary: { rows_written: 7, bytes_written: 513 } };
    });
    exportButton(root).click();
    await settle();

    ipc.closeSession.mockResolvedValueOnce(undefined);
    const buttons = () => Array.from(root.querySelectorAll<HTMLButtonElement>("button"));
    buttons().find((button) => button.textContent === "Disconnect")!.click();
    await settle();
    expect(operationAnnouncement(root)).toBeNull();

    ipc.connectSqlite.mockResolvedValueOnce({
      status: "connected",
      session: { ...SYNTHETIC_SESSION, session_id: "replacement-session" },
    });
    buttons().find((button) => button.textContent?.includes("Open SQLite Database"))!.click();
    await settle();
    ipc.exportQuery.mockResolvedValueOnce({ status: "cancelled" });
    exportButton(root).click();
    await settle();
    expect(operationAnnouncement(root)?.textContent).toBe("Export cancelled.");
    const [original, replacement] = ipc.exportQuery.mock.calls;
    expect(original[0]).toBe(SYNTHETIC_SESSION.session_id);
    expect(replacement[0]).toBe("replacement-session");
    expect(replacement[3]).toBe(original[3] + 1);

    finish();
    await settle();
    expect(operationAnnouncement(root)?.textContent).toBe("Export cancelled.");
    expect(statusOrExportText(root)).toBe("Export cancelled.");
  });

  it("surfaces a native refusal as an honest error", async () => {
    const root = await bootConnected();
    ipc.exportQuery.mockImplementation(() =>
      Promise.reject(
        "export refused: only a single read-only SELECT/WITH/VALUES/EXPLAIN statement can be exported",
      ),
    );

    exportButton(root).dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    await settle();

    const error = root.querySelector(".query-panel [role='alert']")?.textContent ?? "";
    expect(error).toContain("export refused");
    expect(operationAnnouncement(root)?.textContent).toBe("");
  });
});

describe("native session close (SPRINT-024 H3)", () => {
  it("Disconnect calls close_session and clears UI state only on native success", async () => {
    const root = await bootConnected();
    expect(root.querySelector(".workspace"), "workspace renders while connected").toBeTruthy();

    // Native close succeeds: the UI clears.
    ipc.closeSession.mockImplementation(() => Promise.resolve());
    const disconnect = Array.from(root.querySelectorAll<HTMLButtonElement>("button")).find((b) =>
      b.textContent === "Disconnect",
    );
    expect(disconnect, "disconnect button must render").toBeTruthy();
    disconnect!.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    await settle();
    expect(ipc.closeSession).toHaveBeenCalledWith("synthetic-session-1");
    expect(root.querySelector(".workspace")).toBeNull();

    // Reconnect and make the native close FAIL: the UI must NOT clear and an
    // honest transient status appears instead.
      ipc.connectSqlite.mockImplementation(() => Promise.resolve({ status: "connected", session: SYNTHETIC_SESSION }));
    ipc.discover.mockImplementation(() => Promise.resolve({ objects: SYNTHETIC_OBJECTS, truncated: false }));
    const open = Array.from(root.querySelectorAll<HTMLButtonElement>("button")).find((b) =>
      b.textContent?.includes("Open SQLite Database"),
    );
    open!.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    await settle();
    ipc.closeSession.mockImplementation(() => Promise.reject("unknown session"));
    const disconnect2 = Array.from(root.querySelectorAll<HTMLButtonElement>("button")).find((b) =>
      b.textContent === "Disconnect",
    );
    disconnect2!.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    await settle();
    expect(
      root.querySelector(".workspace"),
      "a failed native close keeps the UI honestly connected",
    ).toBeTruthy();
    expect(statusOrExportText(root)).toContain("Close failed");
  });
});

describe("Browse export honesty (SPRINT-031)", () => {
  async function invokeMenu(root: HTMLElement, menu: string, label: string): Promise<void> {
    const trigger = Array.from(root.querySelectorAll<HTMLButtonElement>("[role='menuitem'][aria-haspopup]")).find(
      (b) => b.textContent === menu,
    );
    expect(trigger, `${menu} menu`).toBeTruthy();
    trigger!.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    await settle(2);
    const item = Array.from(root.querySelectorAll<HTMLLIElement>("li[role='menuitem']")).find((li) =>
      li.textContent?.includes(label),
    );
    expect(item, `${menu} → ${label}`).toBeTruthy();
    item!.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    await settle();
  }

  it("disables Export on Browse and does not rerun Query SQL", async () => {
    const root = await bootConnected();
    const tree = root.querySelector<HTMLButtonElement>("[role='treeitem'] button.name");
    expect(tree, "navigator object").toBeTruthy();
    tree!.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    await settle();
    await invokeMenu(root, "Data", "Browse");
    expect(document.querySelector("[role='tab'][aria-selected='true']")?.textContent).toContain("Browse");

    ipc.exportQuery.mockClear();
    const file = Array.from(root.querySelectorAll<HTMLButtonElement>("[role='menuitem'][aria-haspopup]")).find(
      (b) => b.textContent === "File",
    );
    file!.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    await settle(2);
    const exportItem = Array.from(root.querySelectorAll<HTMLLIElement>("li[role='menuitem']")).find((li) =>
      li.textContent?.includes("Export query SQL"),
    );
    expect(exportItem?.getAttribute("aria-disabled")).toBe("true");
    expect(exportItem?.querySelector(".reason")?.textContent).toBe("Export from Browse is not available.");
    exportItem!.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    await settle();
    expect(ipc.exportQuery).not.toHaveBeenCalled();

    file!.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    await settle(2);
    window.dispatchEvent(
      new KeyboardEvent("keydown", {
        key: "E",
        bubbles: true,
        cancelable: true,
        metaKey: true,
        shiftKey: true,
      }),
    );
    await settle();
    expect(ipc.exportQuery).not.toHaveBeenCalled();
    expect(root.querySelector(".statusbar .status")?.textContent?.trim()).toBe(
      "Export from Browse is not available.",
    );
  });
});
