// @vitest-environment happy-dom
//
// Command palette App-shell integration proof (SPRINT-021 / M1-11).
//
// DOM-level proof over the REAL App shell (Svelte 5 `mount`) with the IPC
// module and `fetch` mocked:
//
// - `Mod+K` (meta or ctrl) opens the palette; `view.command_palette` routes
//   from the View menu; Mod+K is ignored while a menubar popup is open
//   (mirroring the F1 rule).
// - ZERO-WORK: opening, filtering, arrowing, and executing a local command
//   cause NO fetch and NO IPC invoke. The only allowed fetches are the
//   startup help probe plus the single help-index fetch.
// - A help-topic entry performs exactly ONE `help_open` invoke with the
//   validated page location.
// - The palette object cache is fed by the sidebar `onObjectsChange`
//   callback (discover fires once, never from the palette); a palette object
//   pick routes through the sidebar's selection path; disconnect clears the
//   object cache (stale objects never selectable).
//
// All names/paths/tokens are synthetic.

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
import { encodeHelpIndex } from "./help-topics";
import type { ObjectInfo } from "./ipc";

interface ResponseLike {
  ok: boolean;
  json?: () => Promise<unknown>;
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

function probeOnly(ok: boolean): (input: string) => Promise<ResponseLike> {
  return () => Promise.resolve({ ok });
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

function dialog(): HTMLElement | null {
  return document.querySelector<HTMLElement>("[role='dialog'][aria-label='Command palette']");
}

function paletteInput(): HTMLInputElement {
  const el = document.querySelector<HTMLInputElement>("input[role='combobox']");
  expect(el, "palette input must render").toBeTruthy();
  return el!;
}

function pressModK(meta = true): void {
  window.dispatchEvent(
    new KeyboardEvent("keydown", {
      key: "k",
      metaKey: meta,
      ctrlKey: !meta,
      bubbles: true,
      cancelable: true,
    }),
  );
}

async function openPalette(): Promise<void> {
  pressModK();
  await flush();
  expect(dialog(), "palette must open on Mod+K").not.toBeNull();
}

async function paletteType(text: string): Promise<void> {
  const el = paletteInput();
  el.value = text;
  el.dispatchEvent(new Event("input", { bubbles: true }));
  await flush();
}

async function paletteKey(key: string): Promise<void> {
  paletteInput().dispatchEvent(
    new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true }),
  );
  await flush();
}

async function connectSession(): Promise<void> {
  ipc.connectSqlite.mockImplementation(() => Promise.resolve({ status: "connected", session: SYNTHETIC_SESSION }));
  ipc.discover.mockImplementation(() => Promise.resolve({ objects: SYNTHETIC_OBJECTS, truncated: false }));
  const button = Array.from(document.querySelectorAll<HTMLButtonElement>("button")).find((b) =>
    b.textContent?.includes("Open SQLite Database"),
  );
  expect(button, "connect button must render").toBeTruthy();
  button!.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
  await settle();
}

function expectZeroInvokes(): void {
  for (const [name, mock] of Object.entries(ipc)) {
    expect(mock, `ipc ${name} must not be invoked`).not.toHaveBeenCalled();
  }
}

function clearInvokes(): void {
  for (const mock of Object.values(ipc)) mock.mockClear();
}

describe("command palette App wiring", () => {
  let app: { root: HTMLElement; cleanup: () => void };

  afterEach(() => {
    document.head.querySelector('meta[name="900db-help"]')?.remove();
    app.cleanup();
    document.body.innerHTML = "";
    vi.unstubAllGlobals();
    vi.clearAllMocks();
  });

  it("Mod+K (meta or ctrl) opens the palette; view.command_palette routes from the View menu", async () => {
    const fetchMock = stubFetch(probeOnly(false));
    app = mountApp();
    await settle();
    expect(fetchMock).toHaveBeenCalledTimes(1);

    pressModK(true);
    await flush();
    expect(dialog()).not.toBeNull();
    await paletteKey("Escape");
    expect(dialog()).toBeNull();

    pressModK(false);
    await flush();
    expect(dialog(), "ctrl variant must open too").not.toBeNull();
    await paletteKey("Escape");

    const view = Array.from(
      document.querySelectorAll<HTMLButtonElement>("[role='menuitem'][aria-haspopup]"),
    )[5];
    expect(view?.textContent).toBe("View");
    view.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    await flush();
    const paletteItem = Array.from(
      document.querySelectorAll<HTMLLIElement>("li[role='menuitem']"),
    ).find((li) => li.textContent?.includes("Command palette"));
    expect(paletteItem, "View → Command palette item must render").toBeTruthy();
    expect(paletteItem!.getAttribute("aria-disabled")).toBe("false");
    paletteItem!.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    await flush();
    expect(dialog()).not.toBeNull();
  });

  it("Mod+K is ignored while a menubar popup is open", async () => {
    stubFetch(probeOnly(false));
    app = mountApp();
    await settle();

    const file = Array.from(
      document.querySelectorAll<HTMLButtonElement>("[role='menuitem'][aria-haspopup]"),
    )[0];
    file.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    await flush();
    pressModK();
    await flush();
    expect(dialog()).toBeNull();
  });

  it("ZERO-WORK: open + filter + arrows + Enter(command) causes no fetch and no invoke", async () => {
    const fetchMock = stubFetch(probeOnly(false));
    app = mountApp();
    await settle();
    expect(fetchMock).toHaveBeenCalledTimes(1);
    clearInvokes();

    await openPalette();
    await paletteType("cycle");
    await paletteKey("ArrowDown");
    await paletteKey("ArrowUp");
    await paletteKey("End");
    await paletteKey("Home");
    await paletteKey("Enter");

    expectZeroInvokes();
    expect(fetchMock, "no fetch beyond the startup probe").toHaveBeenCalledTimes(1);
    expect(dialog(), "palette closes after executing a command").toBeNull();
  });

  it("opens a packaged help topic without a startup or palette fetch", async () => {
    const meta = document.createElement("meta");
    meta.name = "900db-help";
    const docs = [{ location: "guide/", title: "Local guide" }];
    meta.content = encodeHelpIndex(JSON.stringify({ docs }));
    document.head.append(meta);
    const fetchMock = stubFetch(probeOnly(false));
    app = mountApp();
    await settle();
    await openPalette();
    await paletteType("local guide");
    await paletteKey("Enter");
    expect(ipc.openHelp).toHaveBeenCalledTimes(1);
    expect(ipc.openHelp).toHaveBeenCalledWith("help/guide/index.html");
    expect(fetchMock).not.toHaveBeenCalled();
  });

  it("help topic entry performs exactly one help_open invoke with the validated page", async () => {
    const index = {
      docs: [
        { location: "", title: "Home" },
        { location: "user-guide/menus-and-commands/", title: "Menus and commands" },
        { location: "user-guide/menus-and-commands/#section", title: "Anchor" },
        { location: "user-guide/exports/index.html", title: "Exports guide" },
      ],
    };
    const fetchMock = stubFetch((input) => {
      if (input === "help/index.html") return Promise.resolve({ ok: true });
      if (input === "help/search/search_index.json")
        return Promise.resolve({ ok: true, json: () => Promise.resolve(index) });
      return Promise.reject(new Error("unexpected fetch"));
    });
    app = mountApp();
    await settle();
    expect(fetchMock).toHaveBeenCalledTimes(2);
    clearInvokes();

    await openPalette();
    await paletteType("menus and commands");
    const option = document.querySelector<HTMLLIElement>("li[role='option']");
    expect(option?.textContent).toContain("Menus and commands");
    await paletteKey("Enter");

    expect(ipc.openHelp).toHaveBeenCalledTimes(1);
    expect(ipc.openHelp).toHaveBeenCalledWith("help/user-guide/menus-and-commands/index.html");
    expect(fetchMock, "no fetch beyond probe + index").toHaveBeenCalledTimes(2);
  });

  it("objects cache feeds the palette from the sidebar callback; a pick routes to the sidebar selection", async () => {
    stubFetch(probeOnly(false));
    app = mountApp();
    await settle();
    await connectSession();
    expect(ipc.discover).toHaveBeenCalledTimes(1);
    clearInvokes();

    await openPalette();
    await paletteType("synthetic_invoices");
    const headers = Array.from(
      document.querySelectorAll<HTMLLIElement>("li[role='presentation'].group-header"),
    ).map((h) => h.textContent);
    expect(headers).toContain("Objects");
    await paletteKey("Enter");

    expect(ipc.discover, "palette must not discover").toHaveBeenCalledTimes(0);
    const selected = document.querySelector<HTMLElement>(
      "[role='treeitem'][aria-selected='true']",
    );
    expect(selected?.textContent).toContain("synthetic_invoices");
  });

  it("disconnect clears the object cache (stale objects never selectable)", async () => {
    const fetchMock = stubFetch(probeOnly(false));
    app = mountApp();
    await settle();
    await connectSession();

    const disconnect = Array.from(
      document.querySelectorAll<HTMLButtonElement>("button"),
    ).find((b) => b.textContent === "Disconnect");
    expect(disconnect, "disconnect button must render").toBeTruthy();
    disconnect!.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    await settle();

    const before = fetchMock.mock.calls.length;
    await openPalette();
    await paletteType("synthetic");
    const listbox = document.querySelector("[role='listbox']");
    expect(listbox?.textContent).toContain("No matches.");
    expect(fetchMock, "palette open after disconnect adds no fetch").toHaveBeenCalledTimes(before);
  });
});
