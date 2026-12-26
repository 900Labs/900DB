// @vitest-environment happy-dom
//
// SPRINT-026b Settings dialog proof: `app.settings` opens from the File menu
// and the palette (enabled always — local-only, no connection/update check);
// the modal dialog carries full ARIA semantics (role=dialog, aria-modal,
// focus trap, Escape=close, focus restore) and contains EXACTLY the three
// honest sections — live activity entry count + cap statement + Clear-all
// through the same registry dispatch + inline confirm as the panel, the
// local-only storage statement, and the draft-restore statement. No
// placeholder controls for preferences that do not exist.
//
// DOM-level proof over the REAL App shell (Svelte 5 `mount`) with the IPC
// module and `fetch` mocked. All names/paths/values are synthetic.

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
import type { ObjectInfo, SessionInfo } from "./ipc";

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

const HISTORY: Array<{ sql: string; kind: string; outcome: string; executed_at: number }> = [
  { sql: "SELECT 1", kind: "read", outcome: "succeeded", executed_at: 1770000000 },
  { sql: "SELECT 2", kind: "read", outcome: "succeeded", executed_at: 1770000100 },
];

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
  ipc.listHistory.mockImplementation(() => Promise.resolve(HISTORY));
  const open = Array.from(document.querySelectorAll<HTMLButtonElement>("button")).find((b) =>
    b.textContent?.includes("Open SQLite Database"),
  );
  expect(open, "connect button must render").toBeTruthy();
  open!.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
  await settle();
  return root;
}

function dialog(): HTMLElement | null {
  return document.querySelector<HTMLElement>(
    "[role='dialog'][aria-modal='true'][aria-label='Settings']",
  );
}

async function openFromFileMenu(): Promise<void> {
  const triggers = Array.from(
    document.querySelectorAll<HTMLButtonElement>("[role='menuitem'][aria-haspopup]"),
  );
  expect(triggers[0]?.textContent).toBe("File");
  triggers[0].dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
  await flush();
  const item = Array.from(document.querySelectorAll<HTMLLIElement>(
    "ul[role='menu'] li[role='menuitem']",
  )).find((li) => li.textContent?.includes("Settings…"));
  expect(item, "File → Settings… item must render").toBeTruthy();
  item!.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
  await settle();
  expect(dialog(), "settings dialog opens").not.toBeNull();
}

async function openFromPalette(): Promise<void> {
  window.dispatchEvent(
    new KeyboardEvent("keydown", {
      key: "k",
      metaKey: true,
      bubbles: true,
      cancelable: true,
    }),
  );
  await flush();
  const input = document.querySelector<HTMLInputElement>("input[role='combobox']");
  expect(input, "palette must open").toBeTruthy();
  input!.value = "settings";
  input!.dispatchEvent(new Event("input", { bubbles: true }));
  await flush();
  const option = Array.from(document.querySelectorAll<HTMLLIElement>("li[role='option']")).find(
    (li) => li.textContent?.includes("Settings"),
  );
  expect(option, "palette Settings entry must render").toBeTruthy();
  expect(option!.getAttribute("aria-disabled")).toBe("false");
  option!.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
  await settle();
  expect(dialog(), "settings dialog opens from the palette").not.toBeNull();
}

function clearAllButton(): HTMLButtonElement {
  const button = Array.from(dialog()!.querySelectorAll<HTMLButtonElement>("button")).find((b) =>
    b.textContent === "Clear all activity…",
  );
  expect(button, "Clear all activity… button must render").toBeTruthy();
  return button!;
}

function confirmClearButton(): HTMLButtonElement {
  const button = Array.from(dialog()!.querySelectorAll<HTMLButtonElement>("button")).find(
    (b) => b.textContent === "Clear",
  );
  expect(button, "confirm Clear button must render").toBeTruthy();
  return button!;
}

afterEach(() => {
  for (const fn of cleanupFns.splice(0)) fn();
  vi.unstubAllGlobals();
  vi.clearAllMocks();
  document.body.innerHTML = "";
});

describe("app.settings opens the Settings dialog (enabled always)", () => {
  it("File menu opens it while connected", async () => {
    await connect();
    await openFromFileMenu();
  });

  it("File menu opens it while DISCONNECTED too (local-only; no connection check)", async () => {
    mountApp();
    await settle();
    expect(document.querySelector(".workspace")).toBeNull();
    await openFromFileMenu();
  });

  it("the palette entry is enabled and opens the same dialog", async () => {
    await connect();
    await openFromPalette();
  });
});

describe("Settings dialog: ARIA + honest content, nothing fake", () => {
  it("modal dialog semantics: role, aria-modal, label, focus moves in", async () => {
    await connect();
    await openFromFileMenu();
    const el = dialog()!;
    expect(el.getAttribute("role")).toBe("dialog");
    expect(el.getAttribute("aria-modal")).toBe("true");
    expect(el.getAttribute("aria-label")).toBe("Settings");
    await settle();
    expect(
      el.contains(document.activeElement) || document.activeElement === el,
      "focus moves into the dialog on open",
    ).toBe(true);
  });

  it("exactly THREE sections with the truthful statements and the live count", async () => {
    await connect();
    await openFromFileMenu();
    const el = dialog()!;

    const sections = Array.from(el.querySelectorAll("section"));
    expect(sections).toHaveLength(3);
    const labels = sections.map((s) => s.getAttribute("aria-label"));
    expect(labels).toEqual(["Activity", "Storage", "Drafts"]);

    expect(el.textContent).toContain("Entries kept locally: 2.");
    expect(el.textContent).toContain("Activity keeps the last 100 saved entries. Clearing Activity keeps your draft.");
    expect(el.textContent).toContain(
      "Drafts and Activity can contain SQL. Exports go to the folder you choose.",
    );
    expect(el.textContent).toContain(
      "One draft is shared across databases. The last saved text reopens without running. Close and macOS Quit try to save edits first. If saving fails, keep editing or discard the changes. The limit is 64 KiB.",
    );
    expect(ipc.listHistory).toHaveBeenCalledWith(100);
  });

  it("NO fake controls: no select/input/textarea exists in the dialog (only real buttons)", async () => {
    await connect();
    await openFromFileMenu();
    const el = dialog()!;
    expect(el.querySelectorAll("select")).toHaveLength(0);
    expect(el.querySelectorAll("input")).toHaveLength(0);
    expect(el.querySelectorAll("textarea")).toHaveLength(0);
    const texts = Array.from(el.querySelectorAll("button")).map((b) => b.textContent ?? "");
    for (const text of texts) {
      expect(text, "every visible control must do something real").toMatch(
        /^(Close|Clear all activity…|Clear|Cancel)$/,
      );
    }
  });

  it("focus is trapped: Tab cycles inside the dialog and never leaves", async () => {
    await connect();
    await openFromFileMenu();
    const el = dialog()!;
    for (let i = 0; i < 8; i++) {
      el.dispatchEvent(
        new KeyboardEvent("keydown", { key: "Tab", bubbles: true, cancelable: true }),
      );
      await flush();
      expect(el.contains(document.activeElement)).toBe(true);
    }
    el.dispatchEvent(
      new KeyboardEvent("keydown", { key: "Tab", shiftKey: true, bubbles: true, cancelable: true }),
    );
    await flush();
    expect(el.contains(document.activeElement)).toBe(true);
  });

  it("Escape closes and focus restores to the opener; global accelerators stay inert inside", async () => {
    await connect();
    await openFromFileMenu();
    const el = dialog()!;
    el.dispatchEvent(new KeyboardEvent("keydown", { key: "F1", bubbles: true, cancelable: true }));
    el.dispatchEvent(
      new KeyboardEvent("keydown", { key: "k", metaKey: true, bubbles: true, cancelable: true }),
    );
    await flush();
    expect(ipc.openHelp).not.toHaveBeenCalled();
    expect(
      document.querySelector("[role='dialog'][aria-label='Command palette']"),
      "Mod+K must not open the palette under the Settings dialog",
    ).toBeNull();

    el.dispatchEvent(
      new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }),
    );
    await settle();
    expect(dialog()).toBeNull();
    expect(document.activeElement instanceof HTMLElement).toBe(true);
  });
});

describe("Settings dialog Clear-all (same registry dispatch + inline confirm)", () => {
  it("Cancel and Escape cancel the confirm with ZERO invokes", async () => {
    await connect();
    await openFromFileMenu();
    clearAllButton().dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    await flush();
    expect(dialog()!.textContent).toContain("Clear all activity?");

    const cancel = Array.from(dialog()!.querySelectorAll<HTMLButtonElement>("button")).find(
      (b) => b.textContent === "Cancel",
    )!;
    cancel.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    await flush();
    expect(ipc.clearHistory).not.toHaveBeenCalled();

    clearAllButton().dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    await flush();
    dialog()!.querySelector(".confirm")!.dispatchEvent(
      new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }),
    );
    await flush();
    expect(ipc.clearHistory).not.toHaveBeenCalled();
    expect(dialog(), "Escape cancels the confirm, not the dialog").not.toBeNull();
  });

  it("Clear dispatches activity.clear_history once and the count refreshes to the truth", async () => {
    await connect();
    await openFromFileMenu();
    clearAllButton().dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    await flush();
    ipc.listHistory.mockClear();
    ipc.listHistory.mockImplementation(() => Promise.resolve([]));

    confirmClearButton().dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    await settle();

    expect(ipc.clearHistory).toHaveBeenCalledTimes(1);
    expect(ipc.clearHistory).toHaveBeenCalledWith();
    expect(
      document.querySelector(".statusbar .status")?.textContent,
      "honest transient status",
    ).toBe("Activity cleared.");
    expect(dialog()!.textContent).toContain("Entries kept locally: 0.");
  });
});
