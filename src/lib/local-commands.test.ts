// @vitest-environment happy-dom
//
// SPRINT-029 local command slice proof: the query-workspace commands
// (`query.clear_result`, `query.new`, `file.close_tab` — single-tab
// semantics) and the three value-copy forms (`data.copy_display` /
// `data.copy_raw` / `data.copy_typed`).
//
// DOM-level proof over the REAL App shell (Svelte 5 `mount`) with the IPC
// module, `fetch`, and the renderer-local clipboard mocked:
//
// - clear_result clears the result grid + status ONLY (editor and draft
//   untouched; zero IPC).
// - new/close_tab blank the editor, clear the result, and persist the empty
//   draft IMMEDIATELY (the saveDraft("") call is asserted, not the
//   debounce); a non-empty draft first asks the inline "Discard the current
//   query draft?" confirm where Cancel/Escape = zero side effects.
// - None of these flows EVER execute anything or record history: zero
//   review/execute/mutation/history invokes (spy-proven).
// - Mod+T / Mod+W are bound and stay inert under the palette, the review
//   dialog, and the confirm itself (existing guard pattern).
// - The copy forms dispatch through the SAME registry path from the grid
//   context menu, the Data menu, and the palette; raw blob copy is DENIED
//   with the honest status and no clipboard write; typed copy includes the
//   binary value.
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
import type { BrowsePage, ExportOutcome, MutationOutcome, ObjectInfo, SessionInfo, StatementReview } from "./ipc";
import type { DbValue as DbValueType } from "./dbvalue";

interface ResponseLike {
  ok: boolean;
}

const RO_SESSION: SessionInfo = {
  session_id: "synthetic-session",
  engine: "sqlite",
  read_only: true,
};

const SYNTHETIC_OBJECTS: ObjectInfo[] = [
  { name: "synthetic_events", kind: "table", columns: [{ name: "id", type_affinity: "integer" }] },
  { name: "synthetic_invoices", kind: "view", columns: [] },
];

const QUERY_ROWS: DbValueType[][] = [
  [{ kind: "integer", value: { digits: "7", bits: 64, signed: true } }],
  [{ kind: "text", value: "alpha" }],
];

const BLOB_ROWS: DbValueType[][] = [
  [
    {
      kind: "binary",
      value: { byte_length: 5, content: { kind: "inline_base64", value: "aGVsbG8=" } },
    },
  ],
];

const READ_REVIEW: StatementReview = {
  review_id: null,
  class: "read_only",
  primary_verb: "SELECT",
  multi_statement: false,
  destructive: false,
};

const WRITE_REVIEW: StatementReview = {
  review_id: "synthetic-review-id",
  class: "data_write",
  primary_verb: "DELETE",
  multi_statement: false,
  destructive: false,
};

function flush(): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, 0));
}

async function settle(times = 6): Promise<void> {
  for (let i = 0; i < times; i++) await flush();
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

async function connect(session = RO_SESSION): Promise<void> {
  mountApp();
  ipc.connectSqlite.mockImplementation(() =>
    Promise.resolve({ status: "connected", session }),
  );
  ipc.discover.mockImplementation(() =>
    Promise.resolve({ objects: SYNTHETIC_OBJECTS, truncated: false }),
  );
  const open = Array.from(document.querySelectorAll<HTMLButtonElement>("button")).find((b) =>
    b.textContent?.includes("Open SQLite Database"),
  );
  expect(open, "connect button must render").toBeTruthy();
  open!.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
  await settle();
  expect(document.querySelector(".workspace"), "workspace renders while connected").toBeTruthy();
}

async function runQuery(rows: DbValueType[][] = QUERY_ROWS): Promise<void> {
  ipc.reviewStatement.mockImplementation(() => Promise.resolve(READ_REVIEW));
  ipc.startQuery.mockImplementation(() =>
    Promise.resolve({ columns: ["id"], rows, truncated: false }),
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

function clearInvokes(): void {
  for (const mock of Object.values(ipc)) mock.mockClear();
  clipboard.copyText.mockClear();
}

// None of the SPRINT-029 flows may execute anything or record history: the
// execute/history surface must stay at ZERO (saveDraft/loadDraft excluded).
function expectZeroExecutionInvokes(): void {
  expect(ipc.reviewStatement).not.toHaveBeenCalled();
  expect(ipc.executeQuery).not.toHaveBeenCalled();
  expect(ipc.startQuery).not.toHaveBeenCalled();
  expect(ipc.executeMutation).not.toHaveBeenCalled();
  expect(ipc.listHistory).not.toHaveBeenCalled();
  expect(ipc.clearHistory).not.toHaveBeenCalled();
}

function textarea(): HTMLTextAreaElement {
  const el = document.querySelector<HTMLTextAreaElement>("textarea.sql");
  expect(el, "SQL editor must render").toBeTruthy();
  return el!;
}

function gridCells(): HTMLTableCellElement[] {
  return Array.from(document.querySelectorAll<HTMLTableCellElement>("td[role='gridcell']"));
}

function click(el: HTMLElement): void {
  el.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
}

function key(el: HTMLElement, k: string, init: KeyboardEventInit = {}): void {
  el.dispatchEvent(
    new KeyboardEvent("keydown", { key: k, bubbles: true, cancelable: true, ...init }),
  );
}

function menuTrigger(label: string): HTMLButtonElement {
  const trigger = Array.from(
    document.querySelectorAll<HTMLButtonElement>("[role='menubar'] button"),
  ).find((b) => b.textContent === label);
  expect(trigger, `${label} menu trigger must render`).toBeTruthy();
  return trigger!;
}

function popupItem(label: string): HTMLLIElement {
  const item = Array.from(
    document.querySelectorAll<HTMLLIElement>("ul[role='menu'] li[role='menuitem']"),
  ).find((li) => li.textContent?.includes(label));
  expect(item, `menu item "${label}" must render`).toBeTruthy();
  return item!;
}

async function invokeFromMenu(menu: string, label: string): Promise<void> {
  click(menuTrigger(menu));
  await flush();
  click(popupItem(label));
  await flush();
}

function discardDialog(): HTMLElement | null {
  return document.querySelector<HTMLElement>(
    "[role='dialog'][aria-label='Discard query draft']",
  );
}

function statusText(): string | null {
  return document.querySelector<HTMLElement>(".statusbar [role='status']")?.textContent ?? null;
}

function queryAnnouncement(): HTMLElement | null {
  return document.querySelector("[aria-live='polite'][aria-atomic='true']");
}

function rightClickCell(index: number): void {
  const cell = gridCells()[index];
  expect(cell, "target cell must render").toBeTruthy();
  cell.dispatchEvent(
    new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: 40, clientY: 60 }),
  );
}

function contextMenuItem(label: string): HTMLLIElement {
  const item = Array.from(
    document.querySelectorAll<HTMLLIElement>(
      "ul[role='menu'][aria-label^='Actions for '] li[role='menuitem']",
    ),
  ).find((li) => li.textContent?.includes(label));
  expect(item, `context item "${label}" must render`).toBeTruthy();
  return item!;
}

afterEach(() => {
  for (const fn of cleanupFns.splice(0)) fn();
  document.body.innerHTML = "";
  vi.unstubAllGlobals();
  vi.clearAllMocks();
});

describe("query workspace commands", () => {
  it("cancels Browse before a late column error, then lets a separate Cancel stop Query review", async () => {
    ipc.discover.mockResolvedValueOnce({ objects: [SYNTHETIC_OBJECTS[1]], truncated: false });
    await connect();
    let finishReview!: (review: StatementReview) => void;
    let failDescription!: (error: Error) => void;
    ipc.reviewStatement.mockReturnValueOnce(new Promise((resolve) => { finishReview = resolve; }));
    ipc.describeObject.mockReturnValueOnce(new Promise((_, reject) => { failDescription = reject; }));
    await runQuery();
    const item = document.querySelector<HTMLElement>("[role='treeitem']")!;
    item.focus();
    key(item, "Enter");
    await settle();
    expect(ipc.describeObject).toHaveBeenCalledExactlyOnceWith(RO_SESSION.session_id, "synthetic_invoices");
    expect(document.querySelector("#browse-tab")?.getAttribute("aria-selected")).toBe("true");

    key(item, ".", { metaKey: true });
    await flush();
    expect(document.querySelector("footer [role='status']")?.textContent).toBe(
      "Browse cancelled before reading rows.",
    );
    key(item, ".", { metaKey: true, repeat: true });
    failDescription(new Error("obsolete column error"));
    await settle();
    expect(document.activeElement).toBe(item);
    expect(document.querySelector(".browse-panel [role='alert']")).toBeNull();
    expect(ipc.browsePage).not.toHaveBeenCalled();
    expect(queryAnnouncement()?.textContent).toBe("");

    key(item, ".", { metaKey: true });
    await flush();
    expect(queryAnnouncement()?.textContent).toBe("Query cancelled before execution.");
    finishReview(READ_REVIEW);
    await settle();
    expect(ipc.startQuery).not.toHaveBeenCalled();
    expect(ipc.browsePage).not.toHaveBeenCalled();
    expect(ipc.cancelOperation).not.toHaveBeenCalled();
  });

  it.each([["Database", "Open object"], ["Data", "Browse"]])(
    "%s → %s keeps a dispatched page visible and cancellable until it settles",
    async (menu, command) => {
      await connect();
      let finishReview!: (review: StatementReview) => void;
      let interruptPage!: (message: string) => void;
      ipc.reviewStatement.mockReturnValueOnce(new Promise((resolve) => { finishReview = resolve; }));
      ipc.browsePage.mockReturnValueOnce(new Promise((_, reject) => { interruptPage = reject; }));
      ipc.cancelOperation.mockResolvedValueOnce(undefined);
      await runQuery();
      key(document.querySelector<HTMLElement>("[role='treeitem']")!, "Enter");
      await settle();
      const pageId = ipc.browsePage.mock.calls[0][7];

      click(document.querySelector<HTMLElement>("#query-tab")!);
      click(document.querySelectorAll<HTMLElement>("[role='treeitem'] .name")[1]);
      await invokeFromMenu(menu, command);
      expect(document.querySelector("#browse-tab")?.getAttribute("aria-selected")).toBe("true");
      expect(document.querySelector(".browse-panel h2")?.textContent).toContain("synthetic_events");
      expect(statusText()).toBe("Wait for the current page or cancel it before opening another object.");
      expect(ipc.describeObject).not.toHaveBeenCalled();
      expect(ipc.browsePage).toHaveBeenCalledTimes(1);

      key(document.body, ".", { metaKey: true });
      await flush();
      expect(ipc.cancelOperation).toHaveBeenCalledExactlyOnceWith(RO_SESSION.session_id, { requestId: pageId });
      expect(statusText()).toBe("Browse cancellation requested.");
      interruptPage("The operation was interrupted.");
      await settle();
      expect(statusText()).toBeNull();
      expect(document.querySelector(".browse-panel [role='alert']")?.textContent).toBe("The operation was interrupted.");
      expect(ipc.describeObject).not.toHaveBeenCalled();
      expect(ipc.browsePage).toHaveBeenCalledTimes(1);
      finishReview(READ_REVIEW);
      await settle();
      expect(ipc.startQuery).toHaveBeenCalledTimes(1);
    },
  );

  it.each(["Browse", "Export"])("lets %s retry a failed Cancel and waits for the actual interruption", async (kind) => {
    await connect();
    await runQuery();
    let interrupt!: (message: string) => void;
    const pending = new Promise<never>((_, reject) => { interrupt = reject; });
    if (kind === "Browse") {
      ipc.browsePage.mockReturnValueOnce(pending);
      key(document.querySelector<HTMLElement>("[role='treeitem']")!, "Enter");
    } else {
      ipc.exportQuery.mockReturnValueOnce(pending);
      key(textarea(), "e", { metaKey: true, shiftKey: true });
    }
    await settle();
    const requestId = kind === "Browse"
      ? ipc.browsePage.mock.calls[0][7]
      : ipc.exportQuery.mock.calls[0][3];
    const cancel = () => key(document.body, ".", { metaKey: true });
    const alert = () => document.querySelector("[role='alert']")?.textContent;
    ipc.cancelOperation
      .mockRejectedValueOnce("Could not request cancellation.")
      .mockResolvedValueOnce(undefined);

    cancel();
    await flush();
    expect(statusText()).toBeNull();
    expect(alert()).toBe("Could not request cancellation.");

    cancel();
    await settle();
    expect(ipc.cancelOperation.mock.calls).toEqual([
      [RO_SESSION.session_id, { requestId }],
      [RO_SESSION.session_id, { requestId }],
    ]);
    expect(alert()).toBeUndefined();
    expect(statusText()).toBe(kind + " cancellation requested.");
    expect(document.querySelector("footer [role='status']")?.getAttribute("aria-live")).toBe("polite");

    interrupt("The operation was interrupted.");
    await flush();
    expect(statusText()).toBeNull();
    expect(alert()).toBe("The operation was interrupted.");
    expect(document.querySelector(".export-msg")).toBeNull();
    cancel();
    expect(ipc.cancelOperation).toHaveBeenCalledTimes(2);
  });

  it("keeps overlapping cancellation notices separate and clears failed attempts on success", async () => {
    await connect();
    await runQuery();
    let finishPage!: (page: BrowsePage) => void;
    let finishExport!: (outcome: ExportOutcome) => void;
    ipc.browsePage.mockReturnValueOnce(new Promise((resolve) => { finishPage = resolve; }));
    ipc.exportQuery.mockReturnValueOnce(new Promise((resolve) => { finishExport = resolve; }));
    let failExportCancel!: (message: string) => void;
    let failPageCancel!: (message: string) => void;
    ipc.cancelOperation
      .mockReturnValueOnce(new Promise((_, reject) => { failExportCancel = reject; }))
      .mockReturnValueOnce(new Promise((_, reject) => { failPageCancel = reject; }));

    key(textarea(), "e", { metaKey: true, shiftKey: true });
    await flush();
    key(textarea(), ".", { metaKey: true });
    const item = document.querySelector<HTMLElement>("[role='treeitem']")!;
    key(item, "Enter");
    await settle();
    key(item, ".", { metaKey: true });
    await flush();
    const notices = () => Array.from(document.querySelectorAll("footer [role='status']"), (el) => el.textContent);
    expect(notices()).toEqual(expect.arrayContaining([
      "Browse cancellation requested.", "Export cancellation requested.",
    ]));

    failExportCancel("Could not request export cancellation.");
    await flush();
    expect(notices()).toEqual(["Browse cancellation requested."]);
    expect(document.querySelector(".query-panel [role='alert']")).not.toBeNull();
    finishExport({
      status: "completed",
      summary: { rows_written: 7, bytes_written: 513, format: "Csv", truncated: false },
    });
    await flush();
    expect(queryAnnouncement()?.textContent).toBe("Exported 7 rows (513 bytes).");
    expect(document.querySelector(".query-panel [role='alert']")).toBeNull();
    expect(notices()).toEqual(["Browse cancellation requested."]);

    failPageCancel("Could not request page cancellation.");
    await flush();
    expect(notices()).toHaveLength(0);
    expect(document.querySelector(".browse-panel [role='alert']")).not.toBeNull();
    finishPage({
      object_name: "synthetic_events", columns: ["id"], rows: QUERY_ROWS, page: 0,
      page_size: 100, truncated: false, paging: "unstable", total_known: false,
    });
    await flush();
    expect(document.querySelector(".browse-panel [role='alert']")).toBeNull();
    expect(document.querySelectorAll(".browse-panel [role='gridcell']")).toHaveLength(2);
  });

  it("keeps distinct Browse, export and write Cancel targets across Clear and Blank query", async () => {
    await connect({ ...RO_SESSION, read_only: false });
    await runQuery();
    let finishPage!: (page: BrowsePage) => void;
    let finishExport!: (outcome: ExportOutcome) => void;
    let finishWrite!: (outcome: MutationOutcome) => void;
    let rejectOldCancel!: (reason: Error) => void;
    ipc.browsePage.mockReturnValueOnce(new Promise((resolve) => { finishPage = resolve; }));
    ipc.exportQuery.mockReturnValueOnce(new Promise((resolve) => { finishExport = resolve; }));
    ipc.executeMutation.mockReturnValueOnce(new Promise((resolve) => { finishWrite = resolve; }));
    ipc.cancelOperation
      .mockResolvedValueOnce(undefined)
      .mockReturnValueOnce(new Promise((_, reject) => { rejectOldCancel = reject; }))
      .mockResolvedValueOnce(undefined);

    const item = document.querySelector<HTMLElement>("[role='treeitem']")!;
    key(item, "Enter");
    await settle();
    const browseId = ipc.browsePage.mock.calls[0][7];
    expect(Number.isSafeInteger(browseId)).toBe(true);
    expect(browseId).toBeGreaterThan(0);
    key(item, ".", { metaKey: true });
    await flush();
    expect(statusText()).toBe("Browse cancellation requested.");
    finishPage({
      object_name: "synthetic_events", columns: ["id"], rows: [], page: 0,
      page_size: 100, truncated: false, paging: "unstable", total_known: false,
    });
    await settle();

    click(document.querySelector<HTMLElement>("#query-tab")!);
    await flush();
    const exportButton = Array.from(document.querySelectorAll<HTMLButtonElement>(".query-panel button"))
      .find((button) => button.textContent === "Export query SQL")!;
    click(exportButton);
    await invokeFromMenu("Query", "Clear result");
    expect(document.querySelector(".query-panel [role='gridcell']")).toBeNull();
    key(textarea(), ".", { metaKey: true });
    await flush();
    expect(statusText()).toBe("Export cancellation requested.");
    const exportId = ipc.exportQuery.mock.calls[0][3];
    expect(exportId).toBe(browseId + 1);
    finishExport({ status: "cancelled" });
    await settle();
    expect(statusText()).toBeNull();
    expect(queryAnnouncement()?.textContent).toBe("Export cancelled.");

    const sql = "DELETE FROM synthetic_events WHERE id = 7";
    textarea().value = sql;
    textarea().dispatchEvent(new Event("input", { bubbles: true }));
    ipc.reviewStatement.mockResolvedValueOnce(WRITE_REVIEW);
    key(textarea(), "Enter", { metaKey: true });
    await settle();
    click(Array.from(document.querySelectorAll<HTMLButtonElement>(".query-panel [role='dialog'] button"))
      .find((button) => button.textContent === "Confirm")!);
    await settle();
    key(textarea(), "t", { metaKey: true });
    await flush();
    click(Array.from(discardDialog()!.querySelectorAll("button")).find((button) => button.textContent === "Discard")!);
    await settle();
    expect(textarea().value).toBe("");
    key(textarea(), ".", { metaKey: true });
    const mutationId = ipc.executeMutation.mock.calls[0][5];
    expect(mutationId).toBe(exportId + 1);
    expect(ipc.executeMutation).toHaveBeenCalledExactlyOnceWith(
      RO_SESSION.session_id, sql, sql, null, WRITE_REVIEW.review_id, mutationId,
    );
    expect(ipc.cancelOperation.mock.calls).toEqual([
      [RO_SESSION.session_id, { requestId: browseId }],
      [RO_SESSION.session_id, { requestId: exportId }],
      [RO_SESSION.session_id, { requestId: mutationId }],
    ]);
    rejectOldCancel(new Error("obsolete export cancellation failure"));
    await settle();
    expect(statusText()).toBe("Write cancellation requested.");
    expect(document.querySelector(".query-panel [role='alert']")).toBeNull();
    finishWrite({ rows_affected: 0 });
    await settle();
    expect(statusText()).toBeNull();
    expect(ipc.exportQuery).toHaveBeenCalledTimes(1);
    expect(ipc.browsePage).toHaveBeenCalledTimes(1);
  });

  it("announces the final query result while Browse has focus", async () => {
    await connect();
    const announcement = queryAnnouncement();
    expect(announcement?.textContent).toBe("");
    ipc.browsePage.mockResolvedValueOnce({
      object_name: "synthetic_events",
      columns: ["id"],
      rows: QUERY_ROWS.slice(0, 1),
      page: 0,
      page_size: 100,
      truncated: false,
      paging: "unstable",
      total_known: false,
    });
    key(document.querySelector<HTMLElement>("[role='treeitem']")!, "Enter");
    await settle();
    const browseTab = document.querySelector<HTMLButtonElement>("#browse-tab")!;
    expect(browseTab.getAttribute("aria-selected")).toBe("true");
    const browseCell = document.querySelector<HTMLTableCellElement>(".browse-panel td[role='gridcell']")!;
    expect(browseCell).toBeTruthy();
    click(document.querySelector<HTMLElement>("#query-tab")!);

    ipc.startQuery.mockResolvedValueOnce({
      columns: ["id"],
      rows: QUERY_ROWS.slice(0, 1),
      truncated: true,
      next_token: "more",
    });
    let finish!: () => void;
    ipc.nextBatch.mockImplementationOnce(async () => {
      await new Promise<void>((resolve) => {
        finish = resolve;
      });
      return { columns: ["id"], rows: QUERY_ROWS.slice(1), truncated: false, next_token: null };
    });
    await runQuery();
    expect(document.querySelectorAll(".query-panel td[role='gridcell']")).toHaveLength(1);
    expect(announcement?.textContent).toBe("");

    click(browseTab);
    await settle();
    browseCell.focus();
    expect(document.querySelector("[aria-labelledby='query-tab'][hidden]")).not.toBeNull();
    finish();
    await settle();
    expect(queryAnnouncement()).toBe(announcement);
    expect(announcement?.textContent).toBe("Query complete. 2 rows returned.");
    expect(announcement?.closest("[hidden], [aria-hidden='true'], [inert]")).toBeNull();
    expect(announcement?.closest("main")).not.toBeNull();
    expect(announcement?.getAttribute("role")).toBe("status");
    expect(document.activeElement).toBe(browseCell);
  });

  it("announces a successful empty result", async () => {
    await connect();
    await runQuery([]);
    expect(queryAnnouncement()?.textContent).toBe("Query complete. 0 rows returned.");
  });

  it("keeps the existing limit status for a truncated preview", async () => {
    await connect();
    ipc.startQuery.mockResolvedValueOnce({
      columns: ["id"],
      rows: QUERY_ROWS,
      truncated: true,
      next_token: null,
    });
    await runQuery();
    expect(document.querySelector(".results [role='status']")?.textContent).toContain(
      "Showing the first 2 rows. More rows exist.",
    );
    expect(queryAnnouncement()?.textContent).toBe("");
  });

  it("discards a late cancel error after Clear result", async () => {
    await connect();
    let finish!: () => void;
    let rejectCancel!: (reason: string) => void;
    ipc.startQuery.mockResolvedValueOnce({
      columns: ["old"],
      rows: QUERY_ROWS,
      truncated: true,
      next_token: "more",
    });
    const pending = new Promise<void>((resolve) => {
      finish = resolve;
    });
    ipc.nextBatch.mockImplementationOnce(async () => {
      await pending;
      return { columns: ["old"], rows: [], truncated: false, next_token: null };
    });
    ipc.cancelOperation.mockRejectedValueOnce("current cancel failure");
    ipc.cancelOperation.mockReturnValueOnce(
      new Promise((_, reject) => {
        rejectCancel = reject;
      }),
    );
    await runQuery();
    key(document.body, ".", { metaKey: true });
    expect(ipc.cancelOperation).toHaveBeenCalledExactlyOnceWith(RO_SESSION.session_id, {
      previewId: ipc.startQuery.mock.calls[0][2],
    });
    await settle();
    expect(document.querySelector(".query-panel [role='alert']")?.textContent).toBe(
      "current cancel failure",
    );
    key(document.body, ".", { metaKey: true });
    expect(ipc.cancelOperation).toHaveBeenCalledTimes(2);
    await invokeFromMenu("Query", "Clear result");
    rejectCancel("obsolete cancel failure");
    finish();
    await settle();
    expect(document.querySelector(".query-panel [role='alert']")).toBeNull();
    expect(gridCells()).toHaveLength(0);
  });

  it("keeps the first page visible if a later pull fails", async () => {
    await connect();
    ipc.startQuery.mockResolvedValueOnce({
      columns: ["id"],
      rows: QUERY_ROWS,
      truncated: true,
      next_token: "first",
    });
    ipc.nextBatch.mockRejectedValueOnce("Could not read the next page.");
    await runQuery();
    expect(ipc.nextBatch).toHaveBeenCalledExactlyOnceWith(RO_SESSION.session_id, "first");
    expect(gridCells()).toHaveLength(2);
    expect(document.querySelector(".query-panel [role='alert']")?.textContent).toContain(
      "Could not read",
    );
    expect(document.querySelector(".results")?.textContent).toContain("incomplete");
    expect(queryAnnouncement()?.textContent).toBe("");
  });

  it.each(["clear", "blank"])("ignores an old batch after %s and a newer run", async (action) => {
    await connect();
    let release!: () => void;
    const pending = new Promise<void>((resolve) => {
      release = resolve;
    });
    ipc.startQuery.mockResolvedValueOnce({
      columns: ["old"],
      rows: QUERY_ROWS,
      truncated: true,
      next_token: "old",
    });
    ipc.nextBatch.mockImplementationOnce(async () => {
      await pending;
      return { columns: ["old"], rows: QUERY_ROWS, truncated: true, next_token: "stale" };
    });
    await runQuery();
    expect(gridCells()).toHaveLength(2);
    if (action === "clear") {
      await invokeFromMenu("Query", "Clear result");
    } else {
      key(document.body, "t", { metaKey: true });
      await flush();
      click(
        Array.from(discardDialog()!.querySelectorAll("button")).find(
          (b) => b.textContent === "Discard",
        )!,
      );
    }
    await settle();
    expect(gridCells()).toHaveLength(0);
    expect(queryAnnouncement()?.textContent).toBe("");
    await runQuery([[{ kind: "text", value: "newer" }]]);
    release();
    await settle();
    expect(ipc.nextBatch).toHaveBeenCalledTimes(1);
    expect(gridCells().map((cell) => cell.textContent)).toEqual(["newer"]);
    expect(queryAnnouncement()?.textContent).toBe("Query complete. 1 row returned.");
    expect(document.querySelector(".query-panel [role='alert']")).toBeNull();
  });

  it("does not execute a classification that resolves after Blank query", async () => {
    await connect();
    let resolveReview!: (review: StatementReview) => void;
    ipc.reviewStatement.mockReturnValueOnce(
      new Promise<StatementReview>((resolve) => {
        resolveReview = resolve;
      }),
    );
    await runQuery();
    key(document.body, "t", { metaKey: true });
    await flush();
    click(
      Array.from(discardDialog()!.querySelectorAll("button")).find(
        (b) => b.textContent === "Discard",
      )!,
    );
    resolveReview(READ_REVIEW);
    await settle();
    expect(textarea().value).toBe("");
    expect(ipc.startQuery).not.toHaveBeenCalled();
    expect(gridCells()).toHaveLength(0);
  });

  it("drops a stale failure while the replacement query is still loading", async () => {
    await connect();
    let rejectOld!: (reason: string) => void;
    let releaseNew!: () => void;
    ipc.startQuery.mockResolvedValueOnce({
      columns: ["old"],
      rows: QUERY_ROWS,
      truncated: true,
      next_token: "old",
    });
    ipc.nextBatch.mockReturnValueOnce(
      new Promise((_, reject) => {
        rejectOld = reject;
      }),
    );
    await runQuery();
    await invokeFromMenu("Query", "Clear result");
    const pending = new Promise<void>((resolve) => {
      releaseNew = resolve;
    });
    ipc.startQuery.mockImplementationOnce(async () => {
      await pending;
      return { columns: ["new"], rows: QUERY_ROWS, truncated: false, next_token: null };
    });
    await runQuery();
    rejectOld("stale error");
    await settle();
    expect(document.querySelector(".query-panel [role='alert']")).toBeNull();
    expect(document.querySelector(".query-panel button.primary")?.textContent).toBe("Running…");
    releaseNew();
    await settle();
    expect(gridCells()).toHaveLength(2);
    expect(document.querySelector(".query-panel button.primary")?.textContent).toBe("Run");
  });

  it("clear_result clears the result grid and status ONLY — editor and draft untouched, zero IPC", async () => {
    await connect();
    await runQuery();
    expect(gridCells()).toHaveLength(2);
    clearInvokes();

    await invokeFromMenu("Query", "Clear result");
    await settle();

    expect(gridCells()).toHaveLength(0);
    expect(document.querySelector(".results .muted")?.textContent).toBe(
      "No results yet. Run the editor with Mod+Enter.",
    );
    expect(document.body.textContent).not.toContain("Draft restored. It has not been run.");
    expect(textarea().value).toBe("SELECT id FROM synthetic_events");
    expect(ipc.saveDraft, "the persisted draft must be untouched").not.toHaveBeenCalled();
    for (const [name, mock] of Object.entries(ipc)) {
      expect(mock, `ipc ${name} must not be invoked by clear_result`).not.toHaveBeenCalled();
    }
  });

  it("clear_result is disabled with the exact reason before any result exists", async () => {
    await connect();
    click(menuTrigger("Query"));
    await flush();
    const item = popupItem("Clear result");
    expect(item.getAttribute("aria-disabled")).toBe("true");
    expect(item.querySelector(".reason")?.textContent).toBe("Run a query first.");
    click(item);
    await flush();
    expect(gridCells()).toHaveLength(0);
    expect(ipc.saveDraft).not.toHaveBeenCalled();
    expectZeroExecutionInvokes();
  });

  it("query.new with a non-empty draft asks the inline confirm; Cancel = zero side effects", async () => {
    await connect();
    await runQuery();
    clearInvokes();

    await invokeFromMenu("Query", "Blank query");
    const dialog = discardDialog();
    expect(dialog, "the discard confirm must open").not.toBeNull();
    expect(dialog!.textContent).toContain("Discard the current query draft?");
    expect(
      Array.from(dialog!.querySelectorAll("button")).map((b) => b.textContent),
    ).toEqual(["Cancel", "Discard"]);
    await flush();
    expect(document.activeElement?.textContent).toBe("Cancel");

    click(Array.from(dialog!.querySelectorAll("button")).find((b) => b.textContent === "Cancel")!);
    await settle();

    expect(discardDialog()).toBeNull();
    expect(textarea().value).toBe("SELECT id FROM synthetic_events");
    expect(gridCells(), "the result must survive a cancelled discard").toHaveLength(2);
    expect(ipc.saveDraft).not.toHaveBeenCalled();
    for (const [name, mock] of Object.entries(ipc)) {
      expect(mock, `ipc ${name} must not be invoked by a cancelled discard`).not.toHaveBeenCalled();
    }
  });

  it("Escape cancels the confirm identically; Tab stays trapped inside it", async () => {
    await connect();
    await runQuery();
    clearInvokes();

    key(menuTrigger("Query"), "t", { metaKey: true });
    await flush();
    const dialog = discardDialog();
    expect(dialog).not.toBeNull();

    key(dialog!, "Tab");
    await flush();
    expect(discardDialog()).not.toBeNull();
    expect(dialog!.contains(document.activeElement)).toBe(true);
    key(dialog!, "Tab", { shiftKey: true });
    await flush();
    expect(dialog!.contains(document.activeElement)).toBe(true);

    key(dialog!, "Escape");
    await settle();
    expect(discardDialog()).toBeNull();
    expect(textarea().value).toBe("SELECT id FROM synthetic_events");
    expect(ipc.saveDraft).not.toHaveBeenCalled();
    expectZeroExecutionInvokes();
  });

  it("Discard (via Mod+T) blanks the editor, clears the result, and persists the empty draft IMMEDIATELY", async () => {
    await connect();
    await runQuery();
    clearInvokes();

    key(document.body, "t", { metaKey: true });
    await flush();
    expect(discardDialog()).not.toBeNull();
    click(Array.from(discardDialog()!.querySelectorAll("button")).find((b) => b.textContent === "Discard")!);
    await settle();

    expect(textarea().value).toBe("");
    expect(gridCells()).toHaveLength(0);
    // The IMMEDIATE call is asserted without advancing any timer: no
    // debounce dependency, no stale-restore window.
    expect(ipc.saveDraft).toHaveBeenCalledTimes(1);
    expect(ipc.saveDraft).toHaveBeenCalledWith("");
    expectZeroExecutionInvokes();
  });

  it("file.close_tab (Mod+W, single-tab semantics) behaves identically", async () => {
    await connect();
    await runQuery();
    clearInvokes();

    key(document.body, "w", { metaKey: true });
    await flush();
    expect(discardDialog()).not.toBeNull();
    click(Array.from(discardDialog()!.querySelectorAll("button")).find((b) => b.textContent === "Discard")!);
    await settle();

    expect(textarea().value).toBe("");
    expect(gridCells()).toHaveLength(0);
    expect(ipc.saveDraft).toHaveBeenCalledTimes(1);
    expect(ipc.saveDraft).toHaveBeenCalledWith("");
    expectZeroExecutionInvokes();
  });

  it("an empty editor skips the confirm: New Query persists the empty draft directly", async () => {
    await connect();
    clearInvokes();

    await invokeFromMenu("Query", "Blank query");
    await settle();

    expect(discardDialog()).toBeNull();
    expect(textarea().value).toBe("");
    expect(ipc.saveDraft).toHaveBeenCalledTimes(1);
    expect(ipc.saveDraft).toHaveBeenCalledWith("");
    expectZeroExecutionInvokes();
  });

  it("a selected object does not re-prefill the freshly blanked editor", async () => {
    await connect();
    const nameButton = document
      .querySelector("[role='treeitem']")
      ?.querySelector<HTMLButtonElement>("button.name");
    expect(nameButton, "object name button must render").toBeTruthy();
    nameButton!.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    await settle();
    expect(textarea().value).toContain("synthetic_events");
    await runQuery();
    clearInvokes();

    key(document.body, "t", { metaKey: true });
    await flush();
    click(Array.from(discardDialog()!.querySelectorAll("button")).find((b) => b.textContent === "Discard")!);
    await settle();

    // The editor must stay blank after New Query even with an object selected.
    expect(textarea().value).toBe("");
  });

  it("after New Query (discard), selecting a DIFFERENT object prefills the editor again", async () => {
    await connect();
    const nameButton = (i: number): HTMLButtonElement => {
      const buttons = Array.from(
        document.querySelectorAll<HTMLButtonElement>("[role='treeitem'] button.name"),
      );
      expect(buttons[i], `object name button ${i} must render`).toBeTruthy();
      return buttons[i]!;
    };
    nameButton(0).dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    await settle();
    expect(textarea().value).toContain("synthetic_events");
    clearInvokes();

    key(document.body, "t", { metaKey: true });
    await flush();
    click(
      Array.from(discardDialog()!.querySelectorAll("button")).find(
        (b) => b.textContent === "Discard",
      )!,
    );
    await settle();
    expect(textarea().value).toBe("");

    // A different selection is an explicit prefill request: the editor must
    // not stay dead after the blank (the pre-fix code de-tracked the
    // prefill effect on the suppress run and never prefilled again).
    nameButton(1).dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    await settle();
    expect(textarea().value).toContain("synthetic_invoices");
  });

  it("New Query with NO selection typed draft, then selecting an object prefills (no linger)", async () => {
    await connect();
    const el = textarea();
    el.value = "SELECT 1";
    el.dispatchEvent(new Event("input", { bubbles: true }));
    await settle();
    clearInvokes();

    key(document.body, "t", { metaKey: true });
    await flush();
    click(
      Array.from(discardDialog()!.querySelectorAll("button")).find(
        (b) => b.textContent === "Discard",
      )!,
    );
    await settle();
    expect(textarea().value).toBe("");

    // The blank happened with no selection live: the guard must not linger
    // and swallow the NEXT selection's prefill (pre-fix behavior).
    document
      .querySelector<HTMLButtonElement>("[role='treeitem'] button.name")!
      .dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    await settle();
    expect(textarea().value).toContain("synthetic_events");
  });

  it("query.new is enabled and works while disconnected (a draft exists without a session)", async () => {
    mountApp();
    await settle();
    expect(document.body.textContent).toContain(
      "Open a SQLite file (Mod+O). New sessions start read-only.",
    );
    expect(
      Array.from(document.querySelectorAll("button")).some(
        (b) => b.textContent === "Open SQLite Database",
      ),
    ).toBe(true);
    clearInvokes();

    click(menuTrigger("Query"));
    await flush();
    const item = popupItem("Blank query");
    expect(item.getAttribute("aria-disabled")).toBe("false");
    click(item);
    await settle();

    expect(discardDialog()).toBeNull();
    expect(ipc.saveDraft).toHaveBeenCalledTimes(1);
    expect(ipc.saveDraft).toHaveBeenCalledWith("");
    expectZeroExecutionInvokes();
  });
});

describe("accelerator inertness under modals", () => {
  it("Mod+T / Mod+W stay inert while the command palette is open", async () => {
    await connect();
    await runQuery();
    clearInvokes();

    key(document.body, "k", { metaKey: true });
    await flush();
    const input = document.querySelector<HTMLInputElement>(
      "[role='dialog'][aria-label='Command palette'] input",
    );
    expect(input, "palette must open").toBeTruthy();
    key(input!, "t", { metaKey: true });
    key(input!, "w", { metaKey: true });
    await settle();

    expect(discardDialog(), "no discard confirm under the palette").toBeNull();
    expect(ipc.saveDraft).not.toHaveBeenCalled();
    key(input!, "Escape");
    await settle();
    expect(textarea().value).toBe("SELECT id FROM synthetic_events");
  });

  it("Mod+W stays inert while the statement review dialog is open", async () => {
    await connect();
    ipc.reviewStatement.mockImplementation(() => Promise.resolve(WRITE_REVIEW));
    const el = textarea();
    el.value = "DELETE FROM synthetic_events";
    el.dispatchEvent(new Event("input", { bubbles: true }));
    const run = Array.from(document.querySelectorAll<HTMLButtonElement>("button")).find(
      (b) => b.textContent === "Run",
    );
    run!.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    await settle();
    const review = document.querySelector<HTMLElement>(
      "[role='dialog'][aria-label='Review native statement']",
    );
    expect(review, "review dialog must open").toBeTruthy();
    clearInvokes();

    key(review!, "w", { metaKey: true });
    await settle();

    expect(discardDialog(), "no discard confirm under the review dialog").toBeNull();
    expect(ipc.saveDraft).not.toHaveBeenCalled();
    expect(ipc.executeMutation).not.toHaveBeenCalled();
  });

  it("Mod+T is inert while the discard confirm itself is open (no double action)", async () => {
    await connect();
    await runQuery();
    clearInvokes();

    key(document.body, "t", { metaKey: true });
    await flush();
    const dialog = discardDialog();
    expect(dialog).not.toBeNull();
    key(dialog!, "t", { metaKey: true });
    key(document.body, "t", { metaKey: true });
    await settle();

    expect(discardDialog(), "the single confirm stays open").not.toBeNull();
    expect(ipc.saveDraft).not.toHaveBeenCalled();
    expect(textarea().value).toBe("SELECT id FROM synthetic_events");
  });
});

describe("value copy forms (grid context, Data menu, palette)", () => {
  it("grid context rows copy display, raw, and typed forms with the labelled statuses — zero IPC", async () => {
    clipboard.copyText.mockImplementation(() => Promise.resolve(true));
    await connect();
    await runQuery();
    clearInvokes();

    rightClickCell(0);
    await flush();
    click(contextMenuItem("Copy display value"));
    await settle();
    expect(clipboard.copyText).toHaveBeenCalledWith("7");
    expect(statusText()).toBe("Copied display value.");

    rightClickCell(0);
    await flush();
    click(contextMenuItem("Copy raw value"));
    await settle();
    expect(clipboard.copyText).toHaveBeenLastCalledWith("7");
    expect(statusText()).toBe("Copied raw value.");

    rightClickCell(0);
    await flush();
    click(contextMenuItem("Copy typed value"));
    await settle();
    expect(clipboard.copyText).toHaveBeenLastCalledWith(
      '{"kind":"integer","value":{"digits":"7","bits":64,"signed":true}}',
    );
    expect(statusText()).toBe("Copied typed value.");

    rightClickCell(1);
    await flush();
    click(contextMenuItem("Copy"));
    await settle();
    expect(clipboard.copyText).toHaveBeenLastCalledWith("alpha");
    expect(statusText()).toBe("Copied.");

    for (const [name, mock] of Object.entries(ipc)) {
      expect(mock, `ipc ${name} must not be invoked by local copies`).not.toHaveBeenCalled();
    }
  });

  it("text copies raw exactly as-is (newlines preserved) and typed round-trips", async () => {
    clipboard.copyText.mockImplementation(() => Promise.resolve(true));
    await connect();
    const multiline: DbValueType[][] = [[{ kind: "text", value: "line one\nline two" }]];
    await runQuery(multiline);
    clearInvokes();

    rightClickCell(0);
    await flush();
    click(contextMenuItem("Copy raw value"));
    await settle();
    expect(clipboard.copyText).toHaveBeenLastCalledWith("line one\nline two");

    rightClickCell(0);
    await flush();
    click(contextMenuItem("Copy typed value"));
    await settle();
    const typed = clipboard.copyText.mock.lastCall?.[0] ?? "";
    expect(JSON.parse(typed)).toEqual({ kind: "text", value: "line one\nline two" });
  });

  it("raw copy of a binary cell is DENIED with the honest status and no clipboard write; typed includes it", async () => {
    clipboard.copyText.mockImplementation(() => Promise.resolve(true));
    await connect();
    await runQuery(BLOB_ROWS);
    clearInvokes();

    rightClickCell(0);
    await flush();
    click(contextMenuItem("Copy raw value"));
    await settle();
    expect(clipboard.copyText).not.toHaveBeenCalled();
    expect(statusText()).toBe("Binary values are not copied as raw text.");

    rightClickCell(0);
    await flush();
    click(contextMenuItem("Copy typed value"));
    await settle();
    expect(clipboard.copyText).toHaveBeenCalledTimes(1);
    expect(JSON.parse(clipboard.copyText.mock.lastCall?.[0] ?? "{}")).toEqual(BLOB_ROWS[0][0]);
    expect(statusText()).toBe("Copied typed value.");
  });

  it("the Data menu dispatches the same registry path (disabled with the exact reason without cell focus)", async () => {
    clipboard.copyText.mockImplementation(() => Promise.resolve(true));
    await connect();

    click(menuTrigger("Data"));
    await flush();
    for (const label of ["Copy display value", "Copy raw value", "Copy typed value"]) {
      const item = popupItem(label);
      expect(item.getAttribute("aria-disabled"), `${label} without focus`).toBe("true");
      expect(item.querySelector(".reason")?.textContent).toBe("Focus a result cell first.");
    }
    click(menuTrigger("Data"));
    await flush();

    await runQuery();
    clearInvokes();
    // Real keyboard focus on a results cell (the SPRINT-027 tracker).
    const header = document.querySelector<HTMLTableCellElement>("[role='columnheader']");
    header!.focus();
    key(header!, "ArrowDown");
    await flush();
    expect(document.activeElement).toBe(gridCells()[0]);

    await invokeFromMenu("Data", "Copy raw value");
    await settle();
    expect(clipboard.copyText).toHaveBeenCalledTimes(1);
    expect(clipboard.copyText).toHaveBeenCalledWith("7");
    expect(statusText()).toBe("Copied raw value.");
    expectZeroExecutionInvokes();
  });

  it("the palette dispatches the same registry path", async () => {
    clipboard.copyText.mockImplementation(() => Promise.resolve(true));
    await connect();
    await runQuery();
    clearInvokes();

    const header = document.querySelector<HTMLTableCellElement>("[role='columnheader']");
    header!.focus();
    key(header!, "ArrowDown");
    await flush();

    key(document.body, "k", { metaKey: true });
    await flush();
    const input = document.querySelector<HTMLInputElement>(
      "[role='dialog'][aria-label='Command palette'] input",
    );
    expect(input).toBeTruthy();
    input!.value = "copy raw";
    input!.dispatchEvent(new Event("input", { bubbles: true }));
    await flush();
    key(input!, "Enter");
    await settle();

    expect(clipboard.copyText).toHaveBeenCalledTimes(1);
    expect(clipboard.copyText).toHaveBeenCalledWith("7");
    expect(statusText()).toBe("Copied raw value.");
    expectZeroExecutionInvokes();
  });

  it("edit.copy still copies the selected object's name when no cell is focused (behavior unchanged)", async () => {
    clipboard.copyText.mockImplementation(() => Promise.resolve(true));
    await connect();
    const nameButton = document
      .querySelector("[role='treeitem']")
      ?.querySelector<HTMLButtonElement>("button.name");
    nameButton!.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    await settle();
    clearInvokes();

    await invokeFromMenu("Edit", "Copy");
    await settle();
    expect(clipboard.copyText).toHaveBeenCalledTimes(1);
    expect(clipboard.copyText).toHaveBeenCalledWith("synthetic_events");
    expect(statusText()).toBe("Copied.");
  });
});
