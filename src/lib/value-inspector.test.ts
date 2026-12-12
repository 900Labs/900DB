// @vitest-environment happy-dom
//
// SPRINT-030 value inspector proof: `data.inspect_value` opens a bounded
// modal inspector over the FOCUSED results-grid cell.
//
// DOM-level proof over the REAL App shell (Svelte 5 `mount`) with the IPC
// module, `fetch`, and the renderer-local clipboard mocked:
//
// - Availability: the SPRINT-029 copy gate (focused cell) enables the
//   command on every surface; tree/editor/no-target disable it with the
//   exact reason; an absent tracker flag fails closed.
// - Dialog: ARIA semantics, focus trap that INCLUDES the value textareas
//   (the SPRINT-023c discrimination), Escape closes, focus restores to the
//   cell, accelerators (F1/Mod+K/Mod+T) stay inert while open.
// - Full-not-truncated: a 5,000-character value renders COMPLETE with the
//   exact chars/bytes size-truth line (never a truncation claim).
// - Untrusted payload: `<script>`/`<img onerror>` markup renders as inert
//   text — zero script/img/anchor elements created, URLs stay text.
// - Binary honesty: decoded byte length (not the base64 length), hex
//   preview of exactly the first 4096 bytes 16-per-line with the exact cap
//   label, raw-copy denial identical to SPRINT-029.
// - No-fork: the typed section equals the `copyTypedText` source; the copy
//   buttons produce the same outputs/denials/statuses as SPRINT-029.
// - Dispatch parity: context menu / Data menu / palette open the SAME
//   dialog with the same value; no-target invoke is inert (status, zero
//   side effects); ZERO execution/history invokes in every flow.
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
import type { ObjectInfo, SessionInfo, StatementReview } from "./ipc";
import type { DbValue as DbValueType } from "./dbvalue";
import { IMPLEMENTED_COMMAND_IDS, MENU_MODEL, PALETTE_COMMANDS, availability } from "./menu-model";
import type { AvailabilityContext } from "./menu-model";
import { RAW_BINARY_DENIED, copyTypedText } from "./copy-forms";
import { GRID_DISPLAY_CAP, gridDisplayText } from "./results-grid";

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
];

const READ_REVIEW: StatementReview = {
  review_id: null,
  class: "read_only",
  primary_verb: "SELECT",
  multi_statement: false,
  destructive: false,
};

// 5,000 characters whose UTF-8 encoding is 10,000 bytes — chars and bytes
// differ, so an exact size-truth line is discriminating.
const BIG_TEXT = "é".repeat(5000);

const PAYLOAD_TEXT =
  '<script>alert(1)</script><img src=x onerror="alert(2)"> see https://example.invalid/';

const INTEGER: DbValueType = {
  kind: "integer",
  value: { digits: "42", bits: 64, signed: true },
};
const REAL: DbValueType = { kind: "float", value: { kind: "finite", value: "3.5" } };
const NULL_VALUE: DbValueType = { kind: "null" };

const SMALL_BLOB: DbValueType = {
  kind: "binary",
  value: { byte_length: 5, content: { kind: "inline_base64", value: "aGVsbG8=" } },
};

function bigBlob(count: number): DbValueType {
  const bytes = new Uint8Array(count);
  for (let i = 0; i < count; i++) bytes[i] = (i * 7 + 1) & 0xff;
  let binary = "";
  for (const b of bytes) binary += String.fromCharCode(b);
  return {
    kind: "binary",
    value: { byte_length: count, content: { kind: "inline_base64", value: btoa(binary) } },
  };
}

// Independent hex recomputation (not the production helper).
function expectedHex(bytes: Uint8Array, from: number, to: number): string {
  const parts: string[] = [];
  for (let i = from; i < to; i++) {
    parts.push(bytes[i]!.toString(16).padStart(2, "0"));
  }
  return parts.join(" ");
}

function flush(): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, 0));
}

async function settle(times = 8): Promise<void> {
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

async function connect(): Promise<void> {
  mountApp();
  ipc.connectSqlite.mockImplementation(() =>
    Promise.resolve({ status: "connected", session: RO_SESSION }),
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

async function runQuery(rows: DbValueType[][], columns: string[] = ["id"]): Promise<void> {
  ipc.reviewStatement.mockImplementation(() => Promise.resolve(READ_REVIEW));
  ipc.startQuery.mockImplementation(() => Promise.resolve({ columns, rows, truncated: false }));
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

// No SPRINT-030 flow may execute anything or record history: the
// execute/history surface must stay at ZERO.
function expectZeroExecutionInvokes(): void {
  expect(ipc.reviewStatement).not.toHaveBeenCalled();
  expect(ipc.executeQuery).not.toHaveBeenCalled();
  expect(ipc.startQuery).not.toHaveBeenCalled();
  expect(ipc.executeMutation).not.toHaveBeenCalled();
  expect(ipc.listHistory).not.toHaveBeenCalled();
  expect(ipc.clearHistory).not.toHaveBeenCalled();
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

async function focusCell(index: number): Promise<HTMLTableCellElement> {
  const header = document.querySelector<HTMLTableCellElement>("[role='columnheader']");
  expect(header, "results header must render").toBeTruthy();
  header!.focus();
  for (let i = 0; i <= index; i++) key(header!, "ArrowDown");
  await flush();
  const cell = gridCells()[index];
  expect(cell, `cell ${index} must render`).toBeTruthy();
  expect(document.activeElement).toBe(cell);
  return cell!;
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

function inspector(): HTMLElement | null {
  return document.querySelector<HTMLElement>(
    "[role='dialog'][aria-modal='true'][aria-label^='Inspect value — ']",
  );
}

function displayTextarea(): HTMLTextAreaElement {
  const el = inspector()!.querySelector<HTMLTextAreaElement>(
    "textarea[aria-label='Full display form']",
  );
  expect(el, "display textarea must render").toBeTruthy();
  return el!;
}

function rawTextarea(): HTMLTextAreaElement | null {
  return inspector()!.querySelector<HTMLTextAreaElement>("textarea[aria-label='Raw text form']");
}

function typedTextarea(): HTMLTextAreaElement {
  const el = inspector()!.querySelector<HTMLTextAreaElement>(
    "textarea[aria-label='Typed JSON form']",
  );
  expect(el, "typed textarea must render").toBeTruthy();
  return el!;
}

function inspectorButton(label: string): HTMLButtonElement {
  const button = Array.from(inspector()!.querySelectorAll<HTMLButtonElement>("button")).find(
    (b) => b.textContent === label,
  );
  expect(button, `inspector button "${label}" must render`).toBeTruthy();
  return button!;
}

function inspectorStatus(): string | null {
  return inspector()!.querySelector<HTMLElement>(".inspector-status")?.textContent ?? null;
}

async function openViaContextMenu(index: number): Promise<void> {
  rightClickCell(index);
  await flush();
  click(contextMenuItem("Inspect value"));
  await settle();
  expect(inspector(), "inspector must open").not.toBeNull();
}

async function closeInspector(): Promise<void> {
  key(inspector()!, "Escape");
  await settle();
  expect(inspector(), "inspector must close").toBeNull();
}

afterEach(() => {
  for (const fn of cleanupFns.splice(0)) fn();
  document.body.innerHTML = "";
  vi.unstubAllGlobals();
  vi.clearAllMocks();
});

describe("data.inspect_value availability (shared registry gate)", () => {
  function ctx(overrides: Partial<AvailabilityContext>): AvailabilityContext {
    return {
      connected: true,
      hasActiveOperation: false,
      helpInstalled: true,
      hasSelectedObject: false,
      copyTargetAvailable: false,
      contextMenuTargetAvailable: false,
      ...overrides,
    };
  }

  it("joined the implemented allowlist and the palette", () => {
    expect(IMPLEMENTED_COMMAND_IDS.has("data.inspect_value")).toBe(true);
    expect(PALETTE_COMMANDS.some((c) => c.id === "data.inspect_value")).toBe(true);
  });

  it("gating matrix: enabled iff connected AND a results-grid cell is focused", () => {
    expect(availability("data.inspect_value", ctx({ resultsCellFocused: true })).enabled).toBe(
      true,
    );
    expect(availability("data.inspect_value", ctx({ resultsCellFocused: false })).enabled).toBe(
      false,
    );
    expect(
      availability("data.inspect_value", ctx({})).enabled,
      "absent tracker flag fails closed",
    ).toBe(false);
    expect(
      availability("data.inspect_value", ctx({ connected: false, resultsCellFocused: true }))
        .enabled,
      "disconnected",
    ).toBe(false);
  });

  it("tree/editor/no-target focus disables it with the exact reason (not the copy target)", () => {
    // A focused tree object satisfies edit.copy/view.context_menu but must
    // NOT satisfy the cell-only inspector gate.
    const treeFocused = ctx({
      hasSelectedObject: true,
      copyTargetAvailable: true,
      contextMenuTargetAvailable: true,
      resultsCellFocused: false,
    });
    expect(availability("edit.copy", treeFocused).enabled).toBe(true);
    const state = availability("data.inspect_value", treeFocused);
    expect(state.enabled).toBe(false);
    expect(state.reason).toBe("Focus a result cell first.");
    expect(availability("data.inspect_value", ctx({ connected: true })).reason).toBe(
      "Focus a result cell first.",
    );
  });

  it("Data menu placement: after the copy variants, before Export", () => {
    const data = MENU_MODEL.find((m) => m.id === "data")!;
    const order = data.items.map((i) => i.id);
    expect(order.indexOf("data.copy_typed")).toBeLessThan(order.indexOf("data.inspect_value"));
    expect(order.indexOf("data.inspect_value")).toBeLessThan(order.indexOf("data.export_scope"));
  });

  it("DOM: enabled on every surface once a cell owns focus; disabled with the exact reason before", async () => {
    await connect();
    await runQuery([[{ kind: "text" as const, value: "alpha" }]]);
    clearInvokes();

    click(menuTrigger("Data"));
    await flush();
    const item = popupItem("Inspect value");
    expect(item.getAttribute("aria-disabled")).toBe("true");
    expect(item.querySelector(".reason")?.textContent).toBe("Focus a result cell first.");
    click(item);
    await settle();
    expect(inspector(), "inert click without a target").toBeNull();
    expectZeroExecutionInvokes();
    click(menuTrigger("Data"));
    await flush();

    await focusCell(0);

    rightClickCell(0);
    await flush();
    expect(contextMenuItem("Inspect value").getAttribute("aria-disabled")).toBe("false");
    key(document.activeElement as HTMLElement, "Escape");
    await flush();

    click(menuTrigger("Data"));
    await flush();
    expect(popupItem("Inspect value").getAttribute("aria-disabled")).toBe("false");
    click(menuTrigger("Data"));
    await flush();

    key(document.body, "k", { metaKey: true });
    await flush();
    const input = document.querySelector<HTMLInputElement>(
      "[role='dialog'][aria-label='Command palette'] input",
    );
    expect(input, "palette must open").toBeTruthy();
    input!.value = "inspect";
    input!.dispatchEvent(new Event("input", { bubbles: true }));
    await flush();
    const option = Array.from(document.querySelectorAll<HTMLLIElement>("li[role='option']")).find(
      (li) => li.textContent?.includes("Inspect value"),
    );
    expect(option!.getAttribute("aria-disabled")).toBe("false");
    key(input!, "Escape");
    await flush();
    expectZeroExecutionInvokes();
  });
});

describe("value inspector dialog: ARIA + keyboard", () => {
  it("opens from the grid context menu labelled with column + 1-based row", async () => {
    await connect();
    await runQuery([
      [{ kind: "integer", value: { digits: "7", bits: 64, signed: true } }],
      [{ kind: "text", value: "alpha" }],
    ]);
    clearInvokes();

    await openViaContextMenu(1);
    const el = inspector()!;
    expect(el.getAttribute("role")).toBe("dialog");
    expect(el.getAttribute("aria-modal")).toBe("true");
    expect(el.getAttribute("aria-label")).toBe("Inspect value — id (row 2)");
    expect(displayTextarea().value).toBe("alpha");
    expectZeroExecutionInvokes();
    await closeInspector();
  });

  it("focus trap INCLUDES the value textareas (SPRINT-023c identity assertion)", async () => {
    await connect();
    await runQuery([[{ kind: "text", value: "alpha" }]]);
    clearInvokes();

    await openViaContextMenu(0);
    const el = inspector()!;
    await settle();
    expect(el.contains(document.activeElement) || document.activeElement === el).toBe(true);

    // The FIRST Tab must land on the display textarea: a trap selector that
    // skipped textareas would jump straight to a button instead.
    key(el, "Tab");
    expect(document.activeElement).toBe(displayTextarea());

    // A full cycle visits every trap element (all three textareas included)
    // and never leaves the dialog.
    const focusables = Array.from(el.querySelectorAll<HTMLElement>("button, textarea")).filter(
      (n) => !n.hasAttribute("disabled"),
    );
    const visited = new Set<Element>([document.activeElement!]);
    for (let i = 0; i < focusables.length + 2; i++) {
      key(el, "Tab");
      visited.add(document.activeElement!);
      expect(el.contains(document.activeElement)).toBe(true);
    }
    for (const node of focusables) {
      expect(visited.has(node), `trap must visit ${node.getAttribute("aria-label")}`).toBe(true);
    }
    key(el, "Tab", { shiftKey: true });
    expect(el.contains(document.activeElement)).toBe(true);
    await closeInspector();
  });

  it("Escape closes and focus restores to the CELL that opened it", async () => {
    await connect();
    await runQuery([[{ kind: "text", value: "alpha" }]]);
    clearInvokes();

    await openViaContextMenu(0);
    const cell = gridCells()[0]!;
    await closeInspector();
    expect(document.activeElement).toBe(cell);
    expectZeroExecutionInvokes();
  });

  it("accelerators (F1/Mod+K/Mod+T) stay inert while the inspector is open", async () => {
    await connect();
    await runQuery([[{ kind: "text", value: "alpha" }]]);
    clearInvokes();

    await openViaContextMenu(0);
    const el = inspector()!;
    key(el, "F1");
    key(el, "k", { metaKey: true });
    key(el, "t", { metaKey: true });
    await settle();
    expect(ipc.openHelp).not.toHaveBeenCalled();
    expect(document.querySelector("[role='dialog'][aria-label='Command palette']")).toBeNull();
    expect(document.querySelector("[role='dialog'][aria-label='Discard query draft']")).toBeNull();
    expect(inspector(), "the inspector stays open").not.toBeNull();

    // Belt-and-braces: even a key dispatched directly on window (bypassing
    // the dialog subtree) hits the App-level open-dialog guard.
    window.dispatchEvent(
      new KeyboardEvent("keydown", { key: "k", metaKey: true, bubbles: true, cancelable: true }),
    );
    await settle();
    expect(document.querySelector("[role='dialog'][aria-label='Command palette']")).toBeNull();
    await closeInspector();
  });

  it("dispatch parity: context menu, Data menu, and palette open the SAME dialog with the same value", async () => {
    await connect();
    await runQuery([
      [{ kind: "text", value: "alpha" }],
      [{ kind: "integer", value: { digits: "9", bits: 64, signed: true } }],
    ]);
    clearInvokes();

    await openViaContextMenu(1);
    expect(inspector()!.getAttribute("aria-label")).toBe("Inspect value — id (row 2)");
    expect(displayTextarea().value).toBe("9");
    await closeInspector();

    await focusCell(1);
    await invokeFromMenu("Data", "Inspect value");
    await settle();
    expect(inspector()!.getAttribute("aria-label")).toBe("Inspect value — id (row 2)");
    expect(displayTextarea().value).toBe("9");
    await closeInspector();

    await focusCell(1);
    key(document.body, "k", { metaKey: true });
    await flush();
    const input = document.querySelector<HTMLInputElement>(
      "[role='dialog'][aria-label='Command palette'] input",
    );
    expect(input).toBeTruthy();
    input!.value = "inspect";
    input!.dispatchEvent(new Event("input", { bubbles: true }));
    await flush();
    key(input!, "Enter");
    await settle();
    expect(inspector()!.getAttribute("aria-label")).toBe("Inspect value — id (row 2)");
    expect(displayTextarea().value).toBe("9");
    await closeInspector();
    expectZeroExecutionInvokes();
    expect(clipboard.copyText).not.toHaveBeenCalled();
  });

  it("disables Inspect when a re-run empties the grid", async () => {
    await connect();
    await runQuery([[{ kind: "text", value: "alpha" }]]);
    await focusCell(0);
    clearInvokes();

    ipc.startQuery.mockImplementationOnce(() =>
      Promise.resolve({ columns: [], rows: [], truncated: false }),
    );
    const run = Array.from(document.querySelectorAll<HTMLButtonElement>("button")).find(
      (b) => b.textContent === "Run",
    );
    run!.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    await settle();
    expect(gridCells()).toHaveLength(0);
    clearInvokes();

    await invokeFromMenu("Data", "Inspect value");
    await settle();
    expect(inspector(), "no dialog can open without a real target").toBeNull();
    expect(popupItem("Inspect value").getAttribute("aria-disabled")).toBe("true");
    expect(clipboard.copyText).not.toHaveBeenCalled();
    expectZeroExecutionInvokes();
  });
});

describe("value inspector: full-not-truncated + size truth", () => {
  it("a 5,000-character value renders COMPLETE with the exact chars/bytes line", async () => {
    await connect();
    await runQuery([[{ kind: "text", value: BIG_TEXT }]]);
    const cell = gridCells()[0];
    expect(cell, "grid must mount the long text cell").toBeTruthy();
    expect(cell!.textContent).toBe(gridDisplayText(BIG_TEXT));
    expect(cell!.textContent).toHaveLength(GRID_DISPLAY_CAP + 1);
    expect(cell!.textContent).not.toBe(BIG_TEXT);
    clearInvokes();

    await openViaContextMenu(0);
    const display = displayTextarea();
    expect(display.value.length).toBe(5000);
    expect(display.value).toBe(BIG_TEXT);
    expect(inspector()!.querySelector(".size-truth")?.textContent).toBe(
      "5000 characters, 10000 UTF-8 bytes. Values are bounded by the native cell ceiling (64 KiB).",
    );
    expect(inspector()!.textContent).not.toContain("truncated");
    expectZeroExecutionInvokes();
    await closeInspector();
  });
});

describe("value inspector: untrusted text is inert", () => {
  it("script/img markup and URLs render as plain text — zero element creation", async () => {
    await connect();
    await runQuery([[{ kind: "text", value: PAYLOAD_TEXT }]]);
    clearInvokes();

    await openViaContextMenu(0);
    const el = inspector()!;
    expect(displayTextarea().value).toBe(PAYLOAD_TEXT);
    expect(rawTextarea()!.value).toBe(PAYLOAD_TEXT);
    expect(JSON.parse(typedTextarea().value)).toEqual({ kind: "text", value: PAYLOAD_TEXT });

    expect(document.querySelectorAll("script")).toHaveLength(0);
    expect(el.querySelectorAll("script, img, iframe, a")).toHaveLength(0);
    expect(el.innerHTML).not.toContain("<script");
    expect(el.innerHTML).not.toContain("<img");
    // URLs stay text: no anchor is ever synthesized from value content.
    expect(el.querySelectorAll("a[href], [href]")).toHaveLength(0);
    expectZeroExecutionInvokes();
    await closeInspector();
  });
});

describe("value inspector: binary honesty", () => {
  it("small blob: decoded length, full hex with the exact label, raw section replaced, raw copy denied, typed present", async () => {
    clipboard.copyText.mockImplementation(() => Promise.resolve(true));
    await connect();
    await runQuery([[SMALL_BLOB]]);
    clearInvokes();

    await openViaContextMenu(0);
    const el = inspector()!;
    expect(displayTextarea().value).toBe("binary<5B>");
    expect(el.textContent).toContain("Decoded byte length: 5 bytes.");
    expect(el.querySelector(".hex-label")?.textContent).toBe("All 5 bytes.");
    expect(el.querySelector(".hex")?.textContent).toBe("68 65 6c 6c 6f");
    expect(rawTextarea(), "binary replaces the raw text section").toBeNull();

    click(inspectorButton("Copy raw value"));
    await settle();
    expect(clipboard.copyText).not.toHaveBeenCalled();
    expect(inspectorStatus()).toBe(RAW_BINARY_DENIED);

    expect(JSON.parse(typedTextarea().value)).toEqual(SMALL_BLOB);
    click(inspectorButton("Copy typed value"));
    await settle();
    expect(clipboard.copyText).toHaveBeenCalledWith(typedTextarea()!.value);
    expect(inspectorStatus()).toBe("Copied typed value.");
    expectZeroExecutionInvokes();
    await closeInspector();
  });

  it("large blob: hex preview shows EXACTLY the first 4096 bytes with the exact cap label", async () => {
    await connect();
    const blob = bigBlob(5000);
    await runQuery([[blob]]);
    clearInvokes();

    await openViaContextMenu(0);
    const el = inspector()!;
    expect(el.textContent).toContain("Decoded byte length: 5000 bytes.");
    expect(el.querySelector(".hex-label")?.textContent).toBe("First 4096 of 5000 bytes.");

    const lines = (el.querySelector(".hex")?.textContent ?? "").split("\n");
    expect(lines).toHaveLength(256);
    const bytes = new Uint8Array(5000);
    for (let i = 0; i < 5000; i++) bytes[i] = (i * 7 + 1) & 0xff;
    expect(lines[0]).toBe(expectedHex(bytes, 0, 16));
    expect(lines[255]).toBe(expectedHex(bytes, 4080, 4096));
    const tokenCount = lines.reduce((n, line) => n + line.split(" ").length, 0);
    expect(tokenCount, "exactly 4096 bytes are previewed").toBe(4096);
    // Full independent recomputation: every previewed line matches the
    // first 4096 bytes and nothing else.
    const expectedLines: string[] = [];
    for (let i = 0; i < 256; i++) {
      expectedLines.push(expectedHex(bytes, i * 16, i * 16 + 16));
    }
    expect(lines.join("\n")).toBe(expectedLines.join("\n"));
    expectZeroExecutionInvokes();
    await closeInspector();
  });
});

describe("value inspector: value semantics + no-fork + copy parity", () => {
  it("NULL / integer / real match dbvalue semantics; typed section equals the copyTypedText source", async () => {
    await connect();
    await runQuery([[NULL_VALUE], [INTEGER], [REAL]]);
    clearInvokes();

    await openViaContextMenu(0);
    expect(displayTextarea().value).toBe("NULL");
    expect(rawTextarea()!.value).toBe("null");
    expect(typedTextarea().value).toBe('{"kind":"null"}');
    expect(typedTextarea().value).toBe(unpack(copyTypedText(NULL_VALUE)));
    await closeInspector();

    await openViaContextMenu(1);
    expect(displayTextarea().value).toBe("42");
    expect(rawTextarea()!.value).toBe("42");
    expect(typedTextarea().value).toBe(unpack(copyTypedText(INTEGER)));
    await closeInspector();

    await openViaContextMenu(2);
    expect(displayTextarea().value).toBe("3.5");
    expect(rawTextarea()!.value).toBe("3.5");
    expect(typedTextarea().value).toBe(unpack(copyTypedText(REAL)));
    await closeInspector();
    expectZeroExecutionInvokes();
  });

  it("copy buttons produce the same outputs and statuses as SPRINT-029 (parametrized pin)", async () => {
    clipboard.copyText.mockImplementation(() => Promise.resolve(true));
    await connect();
    await runQuery([[INTEGER]]);
    clearInvokes();

    await openViaContextMenu(0);
    const cases: Array<[string, string, string]> = [
      ["Copy display value", "42", "Copied display value."],
      ["Copy raw value", "42", "Copied raw value."],
      [
        "Copy typed value",
        '{"kind":"integer","value":{"digits":"42","bits":64,"signed":true}}',
        "Copied typed value.",
      ],
    ];
    for (const [label, text, status] of cases) {
      click(inspectorButton(label));
      await settle();
      expect(clipboard.copyText).toHaveBeenLastCalledWith(text);
      expect(inspectorStatus()).toBe(status);
    }
    // The typed copy is byte-identical to the shared SPRINT-029 helper.
    expect(clipboard.copyText).toHaveBeenLastCalledWith(unpack(copyTypedText(INTEGER)));

    clipboard.copyText.mockImplementationOnce(() => Promise.resolve(false));
    click(inspectorButton("Copy display value"));
    await settle();
    expect(inspectorStatus()).toBe("Copy failed.");

    for (const [name, mock] of Object.entries(ipc)) {
      expect(mock, `ipc ${name} must not be invoked by the inspector`).not.toHaveBeenCalled();
    }
    await closeInspector();
  });
});

function unpack(outcome: { ok: true; text: string } | { ok: false; reason: string }): string {
  if (!outcome.ok) throw new Error("expected an allowed copy outcome");
  return outcome.text;
}
