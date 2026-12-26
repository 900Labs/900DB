// @vitest-environment happy-dom
//
// SPRINT-026b draft persistence proof: startup restore is visibly
// UNEXECUTED (one loadDraft invoke, zero execute/history invokes, empty
// results), saves are debounced (~500 ms), a natively refused oversized
// draft shows the honest transient notice (never a silent truncation), and
// an unavailable store degrades to in-memory-only with no error noise.
//
// DOM-level proof over the REAL App shell (Svelte 5 `mount`) with the IPC
// module and `fetch` mocked. All names/paths/values are synthetic.

import { describe, it, expect, afterEach, beforeEach, vi } from "vitest";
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
  saveDraft: vi.fn((_text: string) => Promise.resolve()),
  watchDraftShutdown: vi.fn((_onRequest: (token: number) => void) => Promise.resolve()),
  resolveDraftShutdown: vi.fn((_token: number, _allow: boolean) => Promise.resolve()),
  listHistory: vi.fn(() => Promise.resolve([] as never[])),
  clearHistory: vi.fn(() => Promise.resolve()),
}));

vi.mock("./ipc", () => ipc);

import App from "../App.svelte";
import type { ObjectInfo, SessionInfo, StatementReview } from "./ipc";
import type { DbValue as DbValueType } from "./dbvalue";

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

const SYNTHETIC_ROWS: DbValueType[][] = [
  [{ kind: "integer", value: { digits: "1", bits: 64, signed: true } }],
];

const READ_REVIEW: StatementReview = {
  review_id: null,
  class: "read_only",
  primary_verb: "SELECT",
  multi_statement: false,
  destructive: false,
};

const OVERSIZED_REFUSAL =
  "local state: draft text exceeds the 65536-byte ceiling; the draft was not saved and the text is not echoed";

const UNAVAILABLE =
  "local state unavailable: the local metadata store could not be opened; preferences, drafts, and history persistence are disabled (sessions and queries are unaffected)";
const RESTORED_SQL = "SELECT restored_draft";
const RESTORED_NOTICE = "Draft restored. It has not been run.";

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

async function connect(): Promise<HTMLElement> {
  const root = mountApp();
  ipc.connectSqlite.mockImplementation(() => Promise.resolve({ status: "connected", session: RO_SESSION }));
  ipc.discover.mockImplementation(() => Promise.resolve({ objects: SYNTHETIC_OBJECTS, truncated: false }));
  await clickButton(root, "Open SQLite Database");
  expect(document.querySelector(".workspace"), "workspace renders while connected").toBeTruthy();
  return root;
}

async function clickButton(root: HTMLElement, label: string): Promise<void> {
  const button = Array.from(root.querySelectorAll<HTMLButtonElement>("button")).find(
    (candidate) => candidate.textContent?.trim() === label,
  );
  expect(button, `${label} button must render`).toBeTruthy();
  button!.click();
  await settle();
}

function textarea(): HTMLTextAreaElement {
  const el = document.querySelector<HTMLTextAreaElement>("textarea.sql");
  expect(el, "SQL editor must render").toBeTruthy();
  return el!;
}

async function typeSql(text: string): Promise<void> {
  const el = textarea();
  el.value = text;
  el.dispatchEvent(new Event("input", { bubbles: true }));
  await flush();
}

// Fake-timer-safe variant: flushes Svelte's microtask batching without any
// timer-based await (a faked setTimeout(0) would never resolve on its own).
async function typeSqlMicro(text: string): Promise<void> {
  const el = textarea();
  el.value = text;
  el.dispatchEvent(new Event("input", { bubbles: true }));
  await Promise.resolve();
  await Promise.resolve();
}

afterEach(() => {
  for (const fn of cleanupFns.splice(0)) fn();
  vi.unstubAllGlobals();
  vi.useRealTimers();
  vi.clearAllMocks();
});

describe("draft restore on startup (CMD-010: visibly unexecuted)", () => {
  it("loads the draft ONCE, seeds the editor, executes nothing, records nothing", async () => {
    ipc.loadDraft.mockImplementation(() => Promise.resolve("SELECT restored_draft"));
    const root = await connect();

    expect(ipc.loadDraft).toHaveBeenCalledTimes(1);
    expect(textarea().value).toBe("SELECT restored_draft");

    // ZERO execution/history invokes beyond the single loadDraft.
    expect(ipc.reviewStatement).not.toHaveBeenCalled();
    expect(ipc.executeQuery).not.toHaveBeenCalled();
    expect(ipc.startQuery).not.toHaveBeenCalled();
    expect(ipc.executeMutation).not.toHaveBeenCalled();
    expect(ipc.listHistory).not.toHaveBeenCalled();

    // Results stay empty and the honest placeholder shows.
    expect(root.querySelector("td[role='gridcell']")).toBeNull();
    expect(root.querySelector(".results .muted")?.textContent).toBe(
      "No results yet. Run the editor with Mod+Enter.",
    );
    expect(root.textContent).toContain("Draft restored. It has not been run.");
    expect(root.querySelector(".error")).toBeNull();
  });

  it("restored draft is editable and running it requires the user's explicit Run", async () => {
    ipc.loadDraft.mockImplementation(() => Promise.resolve("SELECT restored_draft"));
    const root = await connect();
    ipc.reviewStatement.mockImplementation(() => Promise.resolve(READ_REVIEW));
    ipc.startQuery.mockImplementation(() => Promise.resolve({ columns: ["id"], rows: SYNTHETIC_ROWS, truncated: false }));

    await typeSql("SELECT restored_draft_edited");
    expect(root.textContent).not.toContain(RESTORED_NOTICE);
    expect(ipc.startQuery).not.toHaveBeenCalled();
    await clickButton(root, "Run");

    expect(ipc.startQuery).toHaveBeenCalledTimes(1);
    expect(ipc.startQuery).toHaveBeenCalledWith(
      RO_SESSION.session_id,
      "SELECT restored_draft_edited",
      expect.any(Number),
    );
    expect(document.body.textContent).not.toContain("Draft restored. It has not been run.");
  });

  it("clears the notice on manual deletion and keeps it cleared if the text is entered again", async () => {
    ipc.loadDraft.mockResolvedValueOnce(RESTORED_SQL);
    const root = await connect();
    expect(root.textContent).toContain(RESTORED_NOTICE);

    await typeSql("");
    expect(root.textContent).not.toContain(RESTORED_NOTICE);
    await typeSql(RESTORED_SQL);
    expect(root.textContent).not.toContain(RESTORED_NOTICE);
    expect(ipc.startQuery).not.toHaveBeenCalled();
  });

  it("retires the notice on explicit Run even if review fails before execution", async () => {
    ipc.loadDraft.mockResolvedValueOnce(RESTORED_SQL);
    ipc.reviewStatement.mockRejectedValueOnce("Review unavailable");
    const root = await connect();

    await clickButton(root, "Run");

    expect(root.textContent).toContain("Review unavailable");
    expect(root.textContent).not.toContain(RESTORED_NOTICE);
    expect(ipc.reviewStatement).toHaveBeenCalledWith(RO_SESSION.session_id, RESTORED_SQL, expect.any(Number));
    expect(ipc.startQuery).not.toHaveBeenCalled();
    expect(ipc.listHistory).not.toHaveBeenCalled();
  });

  it("keeps the notice after a canceled export and clears it after a completed export across reconnect", async () => {
    ipc.loadDraft.mockResolvedValueOnce(RESTORED_SQL);
    ipc.exportQuery
      .mockResolvedValueOnce({ status: "cancelled" })
      .mockResolvedValueOnce({ status: "completed", summary: { rows_written: 1, bytes_written: 20 } });
    ipc.closeSession.mockResolvedValue(undefined);
    const root = await connect();

    await clickButton(root, "Export query SQL");
    expect(root.textContent).toContain("Export cancelled.");
    expect(root.textContent).toContain(RESTORED_NOTICE);
    await clickButton(root, "Disconnect");
    await clickButton(root, "Open SQLite Database");
    expect(root.textContent).toContain(RESTORED_NOTICE);

    await clickButton(root, "Export query SQL");
    expect(root.textContent).toContain("Exported 1 row (20 bytes).");
    expect(root.textContent).not.toContain(RESTORED_NOTICE);
    await clickButton(root, "Disconnect");
    await clickButton(root, "Open SQLite Database");

    expect(textarea().value).toBe(RESTORED_SQL);
    expect(root.textContent).not.toContain(RESTORED_NOTICE);
    expect(ipc.exportQuery.mock.calls).toEqual([
      [RO_SESSION.session_id, RESTORED_SQL, "Csv", expect.any(Number)],
      [RO_SESSION.session_id, RESTORED_SQL, "Csv", expect.any(Number)],
    ]);
    expect(ipc.loadDraft).toHaveBeenCalledTimes(1);
    expect(ipc.saveDraft).not.toHaveBeenCalled();
    expect(ipc.startQuery).not.toHaveBeenCalled();
    expect(ipc.listHistory).not.toHaveBeenCalled();
  });

  it("store unavailable at startup: silent skip, empty editor, no error noise", async () => {
    ipc.loadDraft.mockImplementation(() => Promise.reject(UNAVAILABLE));
    const root = await connect();

    expect(ipc.loadDraft).toHaveBeenCalledTimes(1);
    expect(textarea().value).toBe("");
    expect(root.querySelector(".error")).toBeNull();
    expect(root.querySelector(".draft-notice")).toBeNull();
    expect(root.querySelector("[role='alert']")).toBeNull();
    expect(root.textContent).not.toContain("Draft restored. It has not been run.");
  });

  it("a slow store cannot lose the race: the editor waits for the seed, never executes", async () => {
    let resolveLoad: ((value: string | null) => void) | undefined;
    // One-shot: consumed by this app instance's single startup load, so the
    // default implementation stays intact for later tests.
    ipc.loadDraft.mockImplementationOnce(
      () =>
        new Promise<string | null>((resolve) => {
          resolveLoad = resolve;
        }),
    );
    const root = await connect();

    // The user connected BEFORE the store answered: the editor mount is
    // gated on the settled seed, so the restored text cannot be dropped by
    // a fast connect — and nothing executed in the meantime.
    expect(ipc.loadDraft).toHaveBeenCalledTimes(1);
    resolveLoad!("SELECT slow_store_draft");
    await settle();

    expect(textarea().value).toBe("SELECT slow_store_draft");
    expect(ipc.reviewStatement).not.toHaveBeenCalled();
    expect(ipc.executeQuery).not.toHaveBeenCalled();
    expect(ipc.startQuery).not.toHaveBeenCalled();
    expect(ipc.executeMutation).not.toHaveBeenCalled();
    expect(ipc.listHistory).not.toHaveBeenCalled();
    expect(root.querySelector("td[role='gridcell']")).toBeNull();
  });
});

describe("draft save is debounced (~500 ms) and honest", () => {
  it("one save per settled edit burst, with the latest text only", async () => {
    await connect();
    vi.useFakeTimers();

    await typeSqlMicro("SELECT debounce_a");
    await vi.advanceTimersByTimeAsync(0);
    await typeSqlMicro("SELECT debounce_b");
    await vi.advanceTimersByTimeAsync(0);
    expect(ipc.saveDraft, "no save before the debounce elapses").not.toHaveBeenCalled();

    await vi.advanceTimersByTimeAsync(499);
    expect(ipc.saveDraft).not.toHaveBeenCalled();

    await vi.advanceTimersByTimeAsync(1);
    expect(ipc.saveDraft).toHaveBeenCalledTimes(1);
    expect(ipc.saveDraft).toHaveBeenCalledWith("SELECT debounce_b");
  });

  it("a later edit schedules exactly one further save", async () => {
    await connect();
    vi.useFakeTimers();

    await typeSqlMicro("SELECT first");
    await vi.advanceTimersByTimeAsync(600);
    expect(ipc.saveDraft).toHaveBeenCalledTimes(1);

    await typeSqlMicro("SELECT second");
    await vi.advanceTimersByTimeAsync(499);
    expect(ipc.saveDraft).toHaveBeenCalledTimes(1);
    await vi.advanceTimersByTimeAsync(1);
    expect(ipc.saveDraft).toHaveBeenCalledTimes(2);
    expect(ipc.saveDraft).toHaveBeenLastCalledWith("SELECT second");
  });

  it("oversized draft: natively refused save shows the transient honest notice once", async () => {
    await connect();
    ipc.saveDraft.mockImplementation(() => Promise.reject(OVERSIZED_REFUSAL));
    vi.useFakeTimers();

    await typeSqlMicro("x".repeat(70 * 1024));
    await vi.advanceTimersByTimeAsync(600);

    expect(ipc.saveDraft).toHaveBeenCalledTimes(1);
    const notice = document.querySelector(".draft-notice");
    expect(notice?.textContent).toBe("Draft not saved: too large.");
    expect(notice?.getAttribute("role")).toBe("status");

    // Transient: the notice clears after its bounded lifetime.
    await vi.advanceTimersByTimeAsync(4000);
    expect(document.querySelector(".draft-notice")).toBeNull();
  });

  it("store unavailable at save time: silent skip (in-memory draft only, no notice)", async () => {
    await connect();
    ipc.saveDraft.mockImplementation(() => Promise.reject(UNAVAILABLE));
    vi.useFakeTimers();

    await typeSqlMicro("SELECT silent_draft");
    await vi.advanceTimersByTimeAsync(600);

    expect(ipc.saveDraft).toHaveBeenCalledTimes(1);
    expect(document.querySelector(".draft-notice")).toBeNull();
    expect(document.querySelector(".error")).toBeNull();
    expect(textarea().value).toBe("SELECT silent_draft");
  });

  it("selecting a navigator object does not overwrite or persist a restored draft", async () => {
    ipc.loadDraft.mockImplementation(() => Promise.resolve("SELECT restored_draft"));
    await connect();
    expect(textarea().value).toBe("SELECT restored_draft");
    ipc.saveDraft.mockClear();

    const treeitem = document.querySelector<HTMLElement>("[role='treeitem']");
    expect(treeitem, "navigator object must render").toBeTruthy();
    treeitem!.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    await settle();

    expect(textarea().value).toBe("SELECT restored_draft");
    expect(ipc.saveDraft).not.toHaveBeenCalled();
  });
});

describe("native shutdown and workspace drafts", () => {
  let request: (token: number) => void;

  beforeEach(() => {
    vi.stubGlobal("isTauri", true);
    ipc.watchDraftShutdown.mockImplementation(async (onRequest) => { request = onRequest; });
    ipc.loadDraft.mockResolvedValue(RESTORED_SQL);
    ipc.saveDraft.mockResolvedValue(undefined);
    ipc.resolveDraftShutdown.mockResolvedValue(undefined);
  });

  function dialog() {
    return document.querySelector<HTMLDialogElement>(".shutdown-dialog[open]");
  }

  it("installs the guard before restore and never replaces an unloaded draft", async () => {
    let finish!: (value: string) => void;
    ipc.loadDraft.mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; }));
    mountApp();
    await flush();
    expect(ipc.watchDraftShutdown).toHaveBeenCalledTimes(1);
    expect(ipc.watchDraftShutdown).toHaveBeenCalledBefore(ipc.loadDraft);
    request(1);
    await flush();
    expect(ipc.resolveDraftShutdown).toHaveBeenCalledWith(1, true);
    expect(ipc.saveDraft).not.toHaveBeenCalled();
    finish(RESTORED_SQL);
    await flush();
    expect(ipc.saveDraft).not.toHaveBeenCalled();
  });

  it("does not save or run an untouched restored draft", async () => {
    await connect();
    request(1);
    await flush();
    expect(ipc.saveDraft).not.toHaveBeenCalled();
    expect(ipc.resolveDraftShutdown).toHaveBeenCalledWith(1, true);
    expect(ipc.reviewStatement).not.toHaveBeenCalled();
    expect(ipc.startQuery).not.toHaveBeenCalled();
  });

  it("flushes the very last input including a deletion before the timer fires", async () => {
    await connect();
    const editor = textarea();
    editor.value = "";
    editor.dispatchEvent(new Event("input", { bubbles: true }));
    request(4);
    request(4);
    await flush();
    expect(ipc.saveDraft.mock.calls).toEqual([[""]]);
    expect(ipc.saveDraft).toHaveBeenCalledBefore(ipc.resolveDraftShutdown);
    expect(ipc.resolveDraftShutdown.mock.calls).toEqual([[4, true]]);
    expect(dialog()).not.toBeNull();
  });

  it("serializes stale and current saves, awaiting both before approval", async () => {
    await connect();
    let failOld!: () => void;
    let finishLatest!: () => void;
    ipc.saveDraft
      .mockImplementationOnce(() => new Promise((_, reject) => { failOld = () => reject(UNAVAILABLE); }))
      .mockImplementationOnce(() => new Promise((resolve) => { finishLatest = resolve; }));
    vi.useFakeTimers();
    await typeSqlMicro("SELECT first");
    await vi.advanceTimersByTimeAsync(500);
    await typeSqlMicro("SELECT second");
    await typeSqlMicro("UPDATE items SET label = 5");
    request(2);
    request(2);
    await vi.advanceTimersByTimeAsync(600);
    expect(ipc.saveDraft.mock.calls).toEqual([["SELECT first"]]);
    expect(ipc.resolveDraftShutdown).not.toHaveBeenCalled();
    failOld();
    await vi.advanceTimersByTimeAsync(0);
    expect(ipc.saveDraft.mock.calls).toEqual([["SELECT first"], ["UPDATE items SET label = 5"]]);
    expect(ipc.resolveDraftShutdown).not.toHaveBeenCalled();
    finishLatest();
    await vi.advanceTimersByTimeAsync(1000);
    expect(ipc.resolveDraftShutdown.mock.calls).toEqual([[2, true]]);
    expect(ipc.saveDraft).toHaveBeenCalledTimes(2);
    expect(ipc.reviewStatement).not.toHaveBeenCalled();
    expect(ipc.executeMutation).not.toHaveBeenCalled();
  });

  it("retries a failed blank even after the editor has disconnected", async () => {
    const root = await connect();
    await clickButton(root, "Disconnect");
    ipc.saveDraft.mockRejectedValueOnce(UNAVAILABLE);
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "w", ctrlKey: true }));
    await flush();
    await clickButton(root, "Discard");
    expect(ipc.saveDraft.mock.calls).toEqual([[""]]);
    request(3);
    await flush();
    expect(ipc.saveDraft.mock.calls).toEqual([[""], [""]]);
    expect(ipc.resolveDraftShutdown.mock.calls).toEqual([[3, true]]);
  });

  it("refuses silent loss after a failed autosave, then saves the corrected text", async () => {
    const root = await connect();
    ipc.saveDraft.mockRejectedValueOnce(OVERSIZED_REFUSAL).mockRejectedValueOnce(OVERSIZED_REFUSAL);
    vi.useFakeTimers();
    await typeSqlMicro("é".repeat(32768) + "x");
    await vi.advanceTimersByTimeAsync(500);
    request(1);
    await vi.advanceTimersByTimeAsync(0);
    expect(ipc.saveDraft).toHaveBeenCalledTimes(2);
    expect(dialog()?.textContent).toContain("Draft not saved");
    expect(ipc.resolveDraftShutdown).not.toHaveBeenCalled();
    vi.useRealTimers();
    await clickButton(root, "Keep editing");
    expect(dialog()).toBeNull();
    expect(textarea().value).toHaveLength(32769);
    await typeSql("é".repeat(32768));
    request(2);
    await flush();
    expect(ipc.saveDraft).toHaveBeenLastCalledWith("é".repeat(32768));
    expect(ipc.resolveDraftShutdown.mock.calls).toEqual([[1, false], [2, true]]);
  });

  it("ignores a late cancel acknowledgement while a new refusal needs a decision", async () => {
    const root = await connect();
    let finish!: () => void;
    ipc.resolveDraftShutdown.mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; }));
    ipc.saveDraft.mockRejectedValue(new Error("private diagnostic"));
    await typeSql("SELECT 123");
    request(1);
    await flush();
    await clickButton(root, "Keep editing");
    request(2);
    await flush();
    finish();
    await flush();
    expect(dialog()?.textContent).toContain("Draft not saved");
    expect(dialog()?.textContent).not.toContain("private diagnostic");
    await clickButton(root, "Discard unsaved changes and close");
    expect(ipc.resolveDraftShutdown.mock.calls).toEqual([[1, false], [2, true]]);
    expect(ipc.saveDraft.mock.calls).toEqual([["SELECT 123"], ["SELECT 123"]]);
  });

  it("ignores a queued duplicate arriving after cancellation", async () => {
    const root = await connect();
    ipc.saveDraft.mockRejectedValue(UNAVAILABLE);
    await typeSql("SELECT 17");
    request(1);
    await flush();
    await clickButton(root, "Keep editing");
    request(1);
    await flush();
    expect(dialog()).toBeNull();
    expect(ipc.saveDraft).toHaveBeenCalledTimes(1);
    expect(ipc.resolveDraftShutdown.mock.calls).toEqual([[1, false]]);
  });

  it("releases the editor on a stale reply and allows another request", async () => {
    await connect();
    ipc.resolveDraftShutdown.mockRejectedValueOnce(new Error("stale"));
    await typeSql("SELECT 11");
    request(1);
    await flush();
    expect(dialog()).toBeNull();
    await typeSql("SELECT 12");
    request(2);
    await flush();
    expect(ipc.saveDraft.mock.calls).toEqual([["SELECT 11"], ["SELECT 12"]]);
    expect(ipc.resolveDraftShutdown.mock.calls).toEqual([[1, true], [2, true]]);
  });

  it("warns when the native guard cannot be registered", async () => {
    ipc.watchDraftShutdown.mockRejectedValueOnce(new Error("private diagnostic"));
    const root = await connect();
    expect(root.textContent).toContain("Draft protection is unavailable");
    expect(root.textContent).not.toContain("private diagnostic");
    expect(textarea().value).toBe(RESTORED_SQL);
  });
});
