// @vitest-environment happy-dom
//
// SPRINT-023c write-mode UI proof: review-first Run routing, the review
// dialog (exact statement, class/destructive/typed-verb from the NATIVE
// review output only), elevation/leave dispatch + status-badge truth, and
// the menu/palette session-mode matrices.
//
// DOM-level proof over the REAL App shell (Svelte 5 `mount`) with the IPC
// module and `fetch` mocked. The renderer must add NO classification rule of
// its own: every dialog datum asserted here comes from the mocked
// `review_statement` output, and every zero-invoke case proves nothing ships
// without the native gate.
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

const RW_SESSION: SessionInfo = {
  session_id: "synthetic-session-rw",
  engine: "sqlite",
  read_only: false,
};
const REVIEW_ID = "synthetic-review-id";

const SYNTHETIC_OBJECTS: ObjectInfo[] = [
  { name: "synthetic_rows", kind: "table", columns: [{ name: "id", type_affinity: "integer" }] },
];

const SYNTHETIC_ROWS: DbValueType[][] = [
  [{ kind: "integer", value: { digits: "1", bits: 64, signed: true } }],
];

const READ_REVIEW: StatementReview = {
  class: "read_only",
  primary_verb: "SELECT",
  multi_statement: false,
  destructive: false,
  review_id: null,
};

function review(overrides: Partial<StatementReview>): StatementReview {
  const isMutation = overrides.class === "data_write" || overrides.class === "schema_change";
  return { ...READ_REVIEW, review_id: isMutation ? REVIEW_ID : null, ...overrides };
}

function flush(): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, 0));
}

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((settle) => {
    resolve = settle;
  });
  return { promise, resolve };
}

async function settle(times = 6): Promise<void> {
  for (let i = 0; i < times; i++) await flush();
}

async function openAnotherDatabase(): Promise<void> {
  window.dispatchEvent(
    new KeyboardEvent("keydown", { key: "o", metaKey: true, bubbles: true, cancelable: true }),
  );
  await settle();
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

async function connect(session: SessionInfo): Promise<HTMLElement> {
  const root = mountApp();
  ipc.connectSqlite.mockImplementation(() => Promise.resolve({ status: "connected", session: session }));
  ipc.discover.mockImplementation(() => Promise.resolve({ objects: SYNTHETIC_OBJECTS, truncated: false }));
  ipc.startQuery.mockImplementation(() => Promise.resolve({ columns: ["id"], rows: SYNTHETIC_ROWS, truncated: false }));
  ipc.executeQuery.mockImplementation(() => Promise.resolve({ columns: ["id"], rows: SYNTHETIC_ROWS, truncated: false }));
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
  expect(document.querySelector(".workspace"), "workspace renders while connected").toBeTruthy();
  return root;
}

function textarea(): HTMLTextAreaElement {
  const el = document.querySelector<HTMLTextAreaElement>("textarea.sql");
  expect(el, "SQL editor must render").toBeTruthy();
  return el!;
}

function runButton(): HTMLButtonElement {
  const button = Array.from(document.querySelectorAll<HTMLButtonElement>("button")).find(
    (b) => b.textContent === "Run",
  );
  expect(button, "run button must render").toBeTruthy();
  return button!;
}

async function typeSql(text: string): Promise<void> {
  const el = textarea();
  el.value = text;
  el.dispatchEvent(new Event("input", { bubbles: true }));
  await flush();
}

async function clickRun(focusFirst = false): Promise<void> {
  const run = runButton();
  if (focusFirst) run.focus();
  run.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
  await settle();
}

function reviewDialog(): HTMLElement | null {
  return document.querySelector<HTMLElement>(
    "[role='dialog'][aria-label='Review native statement']",
  );
}

function confirmButton(): HTMLButtonElement {
  const button = Array.from(reviewDialog()!.querySelectorAll<HTMLButtonElement>("button")).find(
    (b) => b.textContent === "Confirm",
  );
  expect(button, "confirm button must render").toBeTruthy();
  return button!;
}

function typeVerb(text: string): Promise<void> {
  const input = reviewDialog()!.querySelector<HTMLInputElement>("#typed-verb");
  expect(input, "typed-verb input must render").toBeTruthy();
  input!.value = text;
  input!.dispatchEvent(new Event("input", { bubbles: true }));
  return flush();
}

function statusText(): string {
  return document.querySelector<HTMLElement>(".statusbar .status")?.textContent ?? "";
}

function modeToggle(): HTMLButtonElement | null {
  return document.querySelector<HTMLButtonElement>(".statusbar .mode-toggle");
}

function openDatabaseMenu(): Promise<HTMLLIElement[]> {
  const triggers = Array.from(
    document.querySelectorAll<HTMLButtonElement>("[role='menuitem'][aria-haspopup]"),
  );
  expect(triggers[2]?.textContent).toBe("Database");
  triggers[2].dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
  return flush().then(() =>
    Array.from(document.querySelectorAll<HTMLLIElement>("ul[role='menu'] li[role='menuitem']")),
  );
}

function paletteOption(label: string): HTMLLIElement | null {
  return (
    Array.from(document.querySelectorAll<HTMLLIElement>("li[role='option']")).find((li) =>
      li.textContent?.includes(label),
    ) ?? null
  );
}

async function openPalette(): Promise<void> {
  window.dispatchEvent(
    new KeyboardEvent("keydown", { key: "k", metaKey: true, bubbles: true, cancelable: true }),
  );
  await flush();
  const input = document.querySelector<HTMLInputElement>("input[role='combobox']");
  expect(input, "palette must open").toBeTruthy();
  input!.value = "change session";
  input!.dispatchEvent(new Event("input", { bubbles: true }));
  await flush();
}

afterEach(() => {
  for (const fn of cleanupFns.splice(0)) fn();
  vi.unstubAllGlobals();
  vi.clearAllMocks();
});

describe("Run is review-first (native classifier routes everything)", () => {
  it("read-class input: review_statement FIRST, then startQuery with the same string; no dialog", async () => {
    const root = await connect(RO_SESSION);
    ipc.reviewStatement.mockImplementation(() => Promise.resolve(READ_REVIEW));
    const sql = "SELECT id FROM synthetic_rows";
    await typeSql(sql);
    await clickRun();

    expect(ipc.reviewStatement).toHaveBeenCalledTimes(1);
    const previewId = ipc.reviewStatement.mock.calls[0][2];
    expect(Number.isSafeInteger(previewId)).toBe(true);
    expect(ipc.reviewStatement).toHaveBeenCalledWith(RO_SESSION.session_id, sql, previewId);
    expect(ipc.startQuery).toHaveBeenCalledTimes(1);
    expect(ipc.startQuery).toHaveBeenCalledWith(RO_SESSION.session_id, sql, previewId);
    expect(ipc.nextBatch).not.toHaveBeenCalled();
    expect(ipc.executeQuery).not.toHaveBeenCalled();
    expect(
      ipc.reviewStatement.mock.invocationCallOrder[0],
      "review must be invoked before execution",
    ).toBeLessThan(ipc.startQuery.mock.invocationCallOrder[0]);
    expect(reviewDialog()).toBeNull();
    expect(root.querySelector("td[role='gridcell']")).toBeTruthy();
  });

  it("multi-statement input: refused honestly with ZERO execute invokes", async () => {
    await connect(RO_SESSION);
    ipc.reviewStatement.mockImplementation(() =>
      Promise.resolve(review({ class: "unknown", primary_verb: null, multi_statement: true })),
    );
    await typeSql("SELECT 1; DROP TABLE synthetic_rows");
    await clickRun();

    expect(ipc.executeQuery).not.toHaveBeenCalled();
    expect(ipc.startQuery).not.toHaveBeenCalled();
    expect(ipc.executeMutation).not.toHaveBeenCalled();
    expect(reviewDialog()).toBeNull();
    expect(document.querySelector(".error")?.textContent).toBe(
      "Not executed: exactly one statement per run.",
    );
  });

  it("admin-class input: refused honestly with ZERO execute invokes", async () => {
    await connect(RW_SESSION);
    ipc.reviewStatement.mockImplementation(() =>
      Promise.resolve(review({ class: "admin", primary_verb: "PRAGMA" })),
    );
    await typeSql("PRAGMA foreign_keys = ON");
    await clickRun();

    expect(ipc.executeQuery).not.toHaveBeenCalled();
    expect(ipc.startQuery).not.toHaveBeenCalled();
    expect(ipc.executeMutation).not.toHaveBeenCalled();
    expect(reviewDialog()).toBeNull();
    expect(document.querySelector(".error")?.textContent).toBe(
      "Not supported in this build: connection-level statements are never executed.",
    );
  });

  it("unknown-class input: refused honestly with ZERO execute invokes", async () => {
    await connect(RW_SESSION);
    ipc.reviewStatement.mockImplementation(() =>
      Promise.resolve(review({ class: "unknown", primary_verb: null })),
    );
    await typeSql("???");
    await clickRun();

    expect(ipc.executeQuery).not.toHaveBeenCalled();
    expect(ipc.startQuery).not.toHaveBeenCalled();
    expect(ipc.executeMutation).not.toHaveBeenCalled();
    expect(reviewDialog()).toBeNull();
    expect(document.querySelector(".error")?.textContent).toBe(
      "Unrecognized statement — nothing was executed.",
    );
  });

  it("export surfaces the native refusal unchanged (no renderer re-classification)", async () => {
    const root = await connect(RO_SESSION);
    const refusal = "export refused: only a single read-only SELECT/WITH/VALUES/EXPLAIN statement can be exported";
    ipc.exportQuery.mockImplementation(() => Promise.reject(refusal));
    await typeSql("INSERT INTO synthetic_rows VALUES (1)");

    const exportButton = Array.from(root.querySelectorAll<HTMLButtonElement>("button")).find(
      (b) => b.textContent === "Export query SQL",
    );
    exportButton!.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    await settle();

    expect(ipc.reviewStatement, "export never routes through the renderer classifier").not.toHaveBeenCalled();
    expect(root.querySelector(".error")?.textContent).toBe(refusal);
  });
});

describe("review dialog (data write / schema change, single statement)", () => {
  const SQL = "  INSERT INTO\n\tsynthetic_rows(id)\nVALUES (7)  ";

  async function openDialog(reviewData: StatementReview): Promise<void> {
    await connect(RW_SESSION);
    ipc.reviewStatement.mockImplementation(() => Promise.resolve(reviewData));
    await typeSql(SQL);
    await clickRun(true);
    expect(reviewDialog(), "review dialog must open").not.toBeNull();
  }

  it("shows the byte-exact statement, engine, class, and honest notes — from review data only", async () => {
    await openDialog(
      review({ class: "data_write", primary_verb: "INSERT", destructive: false }),
    );
    const dialog = reviewDialog()!;

    expect(dialog.getAttribute("role")).toBe("dialog");
    expect(dialog.getAttribute("aria-modal")).toBe("true");
    expect(dialog.getAttribute("aria-label")).toBe("Review native statement");

    const statement = dialog.querySelector<HTMLTextAreaElement>(".statement")!;
    expect(statement.tagName).toBe("TEXTAREA");
    expect(statement.hasAttribute("readonly")).toBe(true);
    expect(statement.getAttribute("aria-label")).toBe("Exact native statement");
    // Byte-exact: leading/trailing whitespace and embedded newline survive.
    expect(statement.value).toBe(SQL);

    expect(dialog.querySelector(".engine-badge")?.textContent).toBe("sqlite");
    expect(dialog.querySelector(".class-badge")?.textContent).toBe("data write");
    expect(dialog.querySelector(".destructive-warning"), "non-destructive: no warning").toBeNull();
    expect(dialog.querySelector("#typed-verb")).toBeNull();
    const notes = Array.from(dialog.querySelectorAll(".review-note")).map((n) => n.textContent);
    expect(notes.join(" ")).toContain("autocommit");
    expect(notes.join(" ")).toContain("confirm once more in a native dialog");
    expect(dialog.querySelector(".elevate"), "read-write session: no elevation path").toBeNull();
  });

  it("confirm invokes executeMutation with the exact statement echoed byte-for-byte", async () => {
    await openDialog(
      review({ class: "data_write", primary_verb: "INSERT", destructive: false }),
    );
    ipc.executeMutation.mockImplementation(() => Promise.resolve({ rows_affected: 1 }));

    confirmButton().dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    await settle();

    expect(ipc.executeMutation).toHaveBeenCalledTimes(1);
    expect(ipc.executeMutation).toHaveBeenCalledWith(
      RW_SESSION.session_id,
      SQL,
      SQL,
      null,
      REVIEW_ID,
      expect.any(Number),
    );
    expect(reviewDialog()).toBeNull();
    expect(document.querySelector(".export-msg")?.textContent).toBe(
      "Statement applied — rows affected: 1.",
    );
    // Draft preserved byte-for-byte.
    expect(textarea().value).toBe(SQL);
  });

  it("schema change outcome reports honestly without quoting the deterministic 0", async () => {
    await openDialog(
      review({ class: "schema_change", primary_verb: "CREATE", destructive: false }),
    );
    expect(reviewDialog()!.querySelector(".class-badge")?.textContent).toBe("schema change");
    ipc.executeMutation.mockImplementation(() => Promise.resolve({ rows_affected: 0 }));

    confirmButton().dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    await settle();

    expect(ipc.executeMutation).toHaveBeenCalledWith(RW_SESSION.session_id, SQL, SQL, null, REVIEW_ID, expect.any(Number));
    const message = document.querySelector(".export-msg")?.textContent ?? "";
    expect(message).toBe("Schema change applied.");
    expect(message).not.toContain("rows affected: 0");
  });

  it("native refusal (declined OS dialog) surfaces verbatim; draft preserved", async () => {
    await openDialog(
      review({ class: "data_write", primary_verb: "INSERT", destructive: false }),
    );
    const refusal =
      "mutation refused: the native confirmation was declined; nothing was executed";
    ipc.executeMutation.mockImplementation(() => Promise.reject(refusal));

    confirmButton().dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    await settle();

    expect(ipc.executeMutation).toHaveBeenCalledTimes(1);
    expect(document.querySelector(".error")?.textContent).toBe(refusal);
    expect(textarea().value).toBe(SQL);
  });

  it("missing review ID asks for a fresh review without invoking a mutation", async () => {
    await openDialog(review({ class: "data_write", primary_verb: "INSERT", review_id: null }));

    confirmButton().click();
    await settle();

    expect(ipc.executeMutation).not.toHaveBeenCalled();
    expect(reviewDialog()).toBeNull();
    expect(document.querySelector(".error")?.textContent).toBe(
      "Review unavailable. Run the statement again to review it.",
    );
    expect(textarea().value).toBe(SQL);
  });

  it("Cancel invokes NOTHING, keeps the draft, and restores focus to Run", async () => {
    await openDialog(
      review({ class: "data_write", primary_verb: "INSERT", destructive: false }),
    );
    expect(document.activeElement === runButton() || document.activeElement === reviewDialog()).toBe(true);

    const cancel = Array.from(reviewDialog()!.querySelectorAll<HTMLButtonElement>("button")).find(
      (b) => b.textContent === "Cancel",
    )!;
    cancel.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    await settle();

    expect(ipc.executeMutation).not.toHaveBeenCalled();
    expect(ipc.executeQuery).not.toHaveBeenCalled();
    expect(ipc.startQuery).not.toHaveBeenCalled();
    expect(reviewDialog()).toBeNull();
    expect(document.activeElement).toBe(runButton());
    expect(textarea().value).toBe(SQL);
  });

  it("Escape cancels (never confirms): zero invokes, focus restored", async () => {
    await openDialog(
      review({ class: "data_write", primary_verb: "INSERT", destructive: false }),
    );
    reviewDialog()!.dispatchEvent(
      new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }),
    );
    await settle();

    expect(ipc.executeMutation).not.toHaveBeenCalled();
    expect(ipc.executeQuery).not.toHaveBeenCalled();
    expect(ipc.startQuery).not.toHaveBeenCalled();
    expect(reviewDialog()).toBeNull();
    expect(document.activeElement).toBe(runButton());
  });

  it("focus is trapped: Tab and Shift+Tab cycle through the statement textarea and never leave", async () => {
    await openDialog(
      review({ class: "data_write", primary_verb: "INSERT", destructive: false }),
    );
    const dialog = reviewDialog()!;
    const statement = dialog.querySelector<HTMLTextAreaElement>("textarea.statement")!;
    expect(statement, "exact-statement textarea must render").toBeTruthy();

    // Forward: the FIRST Tab from the dialog lands on the statement textarea
    // (it is the first focusable) — keyboard-only users must be able to
    // reach and arrow-scroll the statement they are asked to verify.
    dialog.dispatchEvent(
      new KeyboardEvent("keydown", { key: "Tab", bubbles: true, cancelable: true }),
    );
    await flush();
    expect(document.activeElement).toBe(statement);

    // Complete the forward cycle: every stop stays inside the dialog.
    const visitedForward = new Set<Element>([document.activeElement!]);
    for (let i = 0; i < 5; i++) {
      dialog.dispatchEvent(
        new KeyboardEvent("keydown", { key: "Tab", bubbles: true, cancelable: true }),
      );
      await flush();
      expect(dialog.contains(document.activeElement)).toBe(true);
      visitedForward.add(document.activeElement!);
    }
    expect(visitedForward.has(statement)).toBe(true);

    // Backward: Shift+Tab from Cancel (the last-before-actions stop) must
    // wrap through the textarea too, never escaping the dialog.
    const cancel = Array.from(dialog.querySelectorAll<HTMLButtonElement>("button")).find(
      (b) => b.textContent === "Cancel",
    )!;
    cancel.focus();
    dialog.dispatchEvent(
      new KeyboardEvent("keydown", { key: "Tab", shiftKey: true, bubbles: true, cancelable: true }),
    );
    await flush();
    expect(document.activeElement).toBe(statement);

    const visitedBackward = new Set<Element>([document.activeElement!]);
    for (let i = 0; i < 5; i++) {
      dialog.dispatchEvent(
        new KeyboardEvent("keydown", { key: "Tab", shiftKey: true, bubbles: true, cancelable: true }),
      );
      await flush();
      expect(dialog.contains(document.activeElement)).toBe(true);
      visitedBackward.add(document.activeElement!);
    }
    expect(visitedBackward.has(statement)).toBe(true);
  });

  it("global accelerators stay inert while the review dialog is open", async () => {
    await openDialog(
      review({ class: "data_write", primary_verb: "INSERT", destructive: false }),
    );
    const dialog = reviewDialog()!;
    dialog.dispatchEvent(new KeyboardEvent("keydown", { key: "F1", bubbles: true, cancelable: true }));
    dialog.dispatchEvent(
      new KeyboardEvent("keydown", { key: "k", metaKey: true, bubbles: true, cancelable: true }),
    );
    await flush();
    expect(ipc.openHelp).not.toHaveBeenCalled();
    expect(
      document.querySelector("[role='dialog'][aria-label='Command palette']"),
      "Mod+K must not open the palette under the review dialog",
    ).toBeNull();
  });
});

describe("destructive statements: renderer mirrors the native typed-verb rule", () => {
  const SQL = "DELETE FROM synthetic_rows";

  async function openDestructiveDialog(): Promise<void> {
    await connect(RW_SESSION);
    ipc.reviewStatement.mockImplementation(() =>
      Promise.resolve(review({ class: "data_write", primary_verb: "DELETE", destructive: true })),
    );
    await typeSql(SQL);
    await clickRun();
    expect(reviewDialog()).not.toBeNull();
  }

  it("dialog shows the destructive warning and the labelled typed-verb input", async () => {
    await openDestructiveDialog();
    const dialog = reviewDialog()!;
    expect(dialog.querySelector(".destructive-warning")?.getAttribute("role")).toBe("alert");
    const label = dialog.querySelector("label[for='typed-verb']");
    expect(label?.textContent).toContain("Type DELETE to confirm");
    const input = dialog.querySelector<HTMLInputElement>("#typed-verb");
    expect(input?.tagName).toBe("INPUT");
  });

  it("Confirm is blocked until the typed word matches (trimmed, case-insensitive)", async () => {
    await openDestructiveDialog();
    for (const wrong of ["", "DELTE", "DELETE EXTRA", " drop ", "delet"]) {
      await typeVerb(wrong);
      expect(
        confirmButton().hasAttribute("disabled"),
        `Confirm must stay disabled for typed word ${JSON.stringify(wrong)}`,
      ).toBe(true);
    }
    await typeVerb("  dElEtE  ");
    expect(confirmButton().hasAttribute("disabled")).toBe(false);
  });

  it("a matching word confirms with the trimmed input verbatim; executeMutation receives the exact args", async () => {
    await openDestructiveDialog();
    ipc.executeMutation.mockImplementation(() => Promise.resolve({ rows_affected: 2 }));
    await typeVerb("  dElEtE  ");

    confirmButton().dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    await settle();

    // The renderer passes the trimmed typed word verbatim — the native gate
    // re-derives the case-insensitive verb comparison itself.
    expect(ipc.executeMutation).toHaveBeenCalledTimes(1);
    expect(ipc.executeMutation).toHaveBeenCalledWith(
      RW_SESSION.session_id,
      SQL,
      SQL,
      "dElEtE",
      REVIEW_ID,
      expect.any(Number),
    );
    expect(document.querySelector(".export-msg")?.textContent).toBe(
      "Statement applied — rows affected: 2.",
    );
  });

  it("a blocked Confirm click invokes NOTHING", async () => {
    await openDestructiveDialog();
    await typeVerb("wrong");
    confirmButton().dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    await settle();
    expect(ipc.executeMutation).not.toHaveBeenCalled();
    expect(reviewDialog(), "dialog stays open on a blocked confirm").not.toBeNull();
  });
});

describe("read-only session: the dialog guides toward elevation instead of a dead end", () => {
  const SQL = "UPDATE synthetic_rows SET id = 2 WHERE id = 1";

  async function openReadOnlyMutationDialog(): Promise<void> {
    await connect(RO_SESSION);
    ipc.reviewStatement.mockImplementation(() =>
      Promise.resolve(review({ class: "data_write", primary_verb: "UPDATE", destructive: false })),
    );
    await typeSql(SQL);
    await clickRun();
    expect(reviewDialog()).not.toBeNull();
  }

  it("offers Enable write mode… which dispatches the request flow; confirm stays native-honest", async () => {
    await openReadOnlyMutationDialog();

    const dialog = reviewDialog()!;
    expect(dialog.textContent).toContain("The session is read-only right now.");
    const elevate = Array.from(dialog.querySelectorAll<HTMLButtonElement>("button")).find((b) =>
      b.textContent?.includes("Enable write mode"),
    );
    expect(elevate, "elevation guidance button must render").toBeTruthy();

    ipc.requestChangeSession.mockResolvedValue({ ...RO_SESSION, read_only: false });
    elevate!.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    await settle();

    expect(ipc.requestChangeSession).toHaveBeenCalledTimes(1);
    expect(ipc.requestChangeSession).toHaveBeenCalledWith(RO_SESSION.session_id);
    expect(statusText()).toBe("Write mode enabled for this session.");
    // The session flip is live in the dialog: the read-only note disappears.
    expect(reviewDialog()!.textContent).not.toContain("The session is read-only right now.");
  });

  it("Confirm on a read-only session adds NO renderer rule — the native refusal surfaces verbatim", async () => {
    await openReadOnlyMutationDialog();
    const refusal =
      "mutation refused: write mode is not enabled for this session (request a change session first)";
    ipc.executeMutation.mockImplementation(() => Promise.reject(refusal));

    confirmButton().dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    await settle();

    expect(ipc.executeMutation).toHaveBeenCalledTimes(1);
    expect(document.querySelector(".error")?.textContent).toBe(refusal);
  });
});

describe("status badge: honest mode toggle (single source of truth)", () => {
  it("read-only: aria-pressed=false, click elevates, badge + status reflect the returned SessionInfo", async () => {
    await connect(RO_SESSION);
    const toggle = modeToggle()!;
    expect(toggle.textContent?.trim()).toBe("read-only");
    expect(toggle.getAttribute("aria-pressed")).toBe("false");
    expect(toggle.tagName).toBe("BUTTON");
    expect(toggle.getAttribute("title")).toBe(
      "Sessions are read-only by default; click to review a change of mode",
    );

    ipc.requestChangeSession.mockResolvedValue({ ...RO_SESSION, read_only: false });
    toggle.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    await settle();

    expect(ipc.requestChangeSession).toHaveBeenCalledWith(RO_SESSION.session_id);
    const after = modeToggle()!;
    expect(after.textContent?.trim()).toBe("read-write");
    expect(after.getAttribute("aria-pressed")).toBe("true");
    expect(statusText()).toBe("Write mode enabled for this session.");
  });

  it("read-write: aria-pressed=true, click leaves write mode", async () => {
    await connect(RW_SESSION);
    const toggle = modeToggle()!;
    expect(toggle.textContent?.trim()).toBe("read-write");
    expect(toggle.getAttribute("aria-pressed")).toBe("true");

    ipc.leaveChangeSession.mockResolvedValue({ ...RW_SESSION, read_only: true });
    toggle.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    await settle();

    expect(ipc.leaveChangeSession).toHaveBeenCalledWith(RW_SESSION.session_id);
    const after = modeToggle()!;
    expect(after.textContent?.trim()).toBe("read-only");
    expect(after.getAttribute("aria-pressed")).toBe("false");
    expect(statusText()).toBe("Write mode disabled.");
  });

  it("a declined native elevation keeps the badge read-only and surfaces the native message", async () => {
    await connect(RO_SESSION);
    ipc.requestChangeSession.mockImplementation(() =>
      Promise.reject(
        "elevation refused: the native confirmation was declined; the session stays read-only",
      ),
    );
    modeToggle()!.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    await settle();

    const after = modeToggle()!;
    expect(after.textContent?.trim()).toBe("read-only");
    expect(after.getAttribute("aria-pressed")).toBe("false");
    expect(statusText()).toContain("elevation refused");
  });

  it("disconnected: no mode toggle renders at all", async () => {
    const root = mountApp();
    await settle();
    expect(root.querySelector(".workspace")).toBeNull();
    expect(modeToggle()).toBeNull();
  });

  it("disconnect ends elevation: closing the session clears the badge", async () => {
    await connect(RW_SESSION);
    expect(modeToggle()).not.toBeNull();
    ipc.closeSession.mockImplementation(() => Promise.resolve());
    const disconnect = Array.from(document.querySelectorAll<HTMLButtonElement>("button")).find(
      (b) => b.textContent === "Disconnect",
    );
    disconnect!.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    await settle();
    expect(modeToggle(), "no toggle once disconnected").toBeNull();
  });
});

describe("replacing the active database", () => {
  const REPLACEMENT: SessionInfo = { ...RO_SESSION, session_id: "synthetic-replacement" };
  const SQL = "SELECT id FROM synthetic_rows";

  it("preserves the current draft and preview when the picker is cancelled or the open fails", async () => {
    const root = await connect(RO_SESSION);
    ipc.reviewStatement.mockResolvedValue(READ_REVIEW);
    await typeSql(SQL);
    await clickRun();
    const cell = root.querySelector("td[role='gridcell']");
    expect(cell).not.toBeNull();

    ipc.connectSqlite.mockResolvedValueOnce({ status: "cancelled" });
    await openAnotherDatabase();
    expect(root.querySelector("td[role='gridcell']")).toBe(cell);

    ipc.connectSqlite.mockRejectedValueOnce("Could not open database.");
    await openAnotherDatabase();
    expect(root.querySelector("td[role='gridcell']")).toBe(cell);
    expect(root.querySelector(".connect-error")?.textContent).toBe("Could not open database.");
    expect(textarea().value).toBe(SQL);
    expect(ipc.closeSession).not.toHaveBeenCalled();
  });

  it("shows close failure without losing the successfully opened replacement", async () => {
    const root = await connect(RW_SESSION);
    await typeSql(SQL);
    ipc.connectSqlite.mockResolvedValueOnce({ status: "connected", session: REPLACEMENT });
    ipc.closeSession.mockRejectedValueOnce("Close outcome unavailable.");
    await openAnotherDatabase();

    expect(ipc.closeSession).toHaveBeenCalledExactlyOnceWith(RW_SESSION.session_id);
    expect(root.querySelector(".connect-error")?.textContent).toContain(
      "Could not confirm that the previous session closed.",
    );
    expect(textarea().value).toBe(SQL);
    expect(modeToggle()?.textContent?.trim()).toBe("read-only");

    ipc.reviewStatement.mockResolvedValueOnce(READ_REVIEW);
    await clickRun();
    expect(ipc.startQuery).toHaveBeenCalledExactlyOnceWith(REPLACEMENT.session_id, SQL, expect.any(Number));
  });

  it("drops the old preview reply before it can populate the grid or pull another batch", async () => {
    const root = await connect(RO_SESSION);
    const batch = deferred<{ columns: string[]; rows: DbValueType[][]; truncated: boolean }>();
    ipc.reviewStatement.mockResolvedValue(READ_REVIEW);
    ipc.startQuery.mockReturnValueOnce(batch.promise);
    await typeSql(SQL);
    await clickRun();
    expect(ipc.startQuery).toHaveBeenCalledExactlyOnceWith(RO_SESSION.session_id, SQL, expect.any(Number));

    ipc.connectSqlite.mockResolvedValueOnce({ status: "connected", session: REPLACEMENT });
    ipc.closeSession.mockResolvedValueOnce(undefined);
    await openAnotherDatabase();
    batch.resolve({ columns: ["old_preview"], rows: SYNTHETIC_ROWS, truncated: true });
    await settle();

    expect(ipc.nextBatch).not.toHaveBeenCalled();
    expect(root.querySelector("td[role='gridcell']")).toBeNull();
    expect(root.textContent).not.toContain("old_preview");
    expect(textarea().value).toBe(SQL);
    expect(runButton().disabled).toBe(false);
  });

  it("ignores a write-mode reply that arrives after its session was replaced", async () => {
    await connect(RO_SESSION);
    const mode = deferred<SessionInfo>();
    ipc.requestChangeSession.mockReturnValueOnce(mode.promise);
    modeToggle()!.click();
    expect(ipc.requestChangeSession).toHaveBeenCalledExactlyOnceWith(RO_SESSION.session_id);

    ipc.connectSqlite.mockResolvedValueOnce({ status: "connected", session: REPLACEMENT });
    ipc.closeSession.mockResolvedValueOnce(undefined);
    await openAnotherDatabase();
    mode.resolve({ ...RO_SESSION, read_only: false });
    await settle();

    expect(modeToggle()?.textContent?.trim()).toBe("read-only");
    expect(statusText()).toBe("");
    ipc.reviewStatement.mockResolvedValueOnce(READ_REVIEW);
    await typeSql(SQL);
    await clickRun();
    expect(ipc.startQuery).toHaveBeenCalledExactlyOnceWith(REPLACEMENT.session_id, SQL, expect.any(Number));
  });
});

describe("menu + palette session-mode matrices (same shared evaluator)", () => {
  it("Database menu: request enabled / leave disabled while read-only; inverse while read-write", async () => {
    await connect(RO_SESSION);
    const items = await openDatabaseMenu();
    const request = items.find((li) => li.textContent?.includes("Request change session"))!;
    const leave = items.find((li) => li.textContent?.includes("Leave change session"))!;
    expect(request.getAttribute("aria-disabled")).toBe("false");
    expect(leave.getAttribute("aria-disabled")).toBe("true");
    expect(leave.querySelector(".reason")?.textContent).toBe("The session is already read-only.");
  });

  it("Database menu flips honestly once the session is read-write", async () => {
    await connect(RW_SESSION);
    const items = await openDatabaseMenu();
    const request = items.find((li) => li.textContent?.includes("Request change session"))!;
    const leave = items.find((li) => li.textContent?.includes("Leave change session"))!;
    expect(request.getAttribute("aria-disabled")).toBe("true");
    expect(request.querySelector(".reason")?.textContent).toBe(
      "Write mode is already enabled for this session.",
    );
    expect(leave.getAttribute("aria-disabled")).toBe("false");
  });

  it("palette entries share the same states (no policy fork)", async () => {
    await connect(RO_SESSION);
    await openPalette();
    const request = paletteOption("Request change session");
    const leave = paletteOption("Leave change session");
    expect(request?.getAttribute("aria-disabled")).toBe("false");
    expect(leave?.getAttribute("aria-disabled")).toBe("true");
    expect(leave?.querySelector(".reason")?.textContent).toBe("The session is already read-only.");
  });

  it("menu dispatch reaches the same elevation flow as the badge", async () => {
    await connect(RO_SESSION);
    const items = await openDatabaseMenu();
    ipc.requestChangeSession.mockResolvedValue({ ...RO_SESSION, read_only: false });
    const request = items.find((li) => li.textContent?.includes("Request change session"))!;
    request.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    await settle();
    expect(ipc.requestChangeSession).toHaveBeenCalledWith(RO_SESSION.session_id);
    expect(modeToggle()!.getAttribute("aria-pressed")).toBe("true");
  });
});
