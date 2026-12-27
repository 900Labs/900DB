// @vitest-environment happy-dom
//
// Installed in-app help renderer wiring (SPRINT-020 / M1-13 first slice).
//
// DOM-level proof over the REAL App shell (mounted with Svelte 5 `mount`)
// with the IPC module mocked. A production build uses embedded metadata.
// On the dev server the startup probe (same-origin bundle fetch)
// caches `helpInstalled`, the Help menu item flips enabled/disabled with the
// honest reason, `help.open_local` dispatch reaches the mocked `openHelp`,
// F1 shares the same path (inert when the package is absent), and menu
// interaction performs NO further fetch (cached-only menu discovery). Since
// SPRINT-021 a successful probe also fetches the local help search index
// ONCE (palette topic cache); menu/palette interaction still fetches nothing.
//
// Not covered here (documented limits): the native window open-or-focus path
// lives in Rust (`help_open`) and is covered by `src-tauri/tests/help_window.rs`
// + the boundary drift test; the mock runtime cannot host a real webview.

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

function flush(): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, 0));
}

function stubFetch(impl: () => Promise<{ ok: boolean }>): ReturnType<typeof vi.fn> {
  const fetchMock = vi.fn(impl);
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

function menuTriggers(): HTMLButtonElement[] {
  return Array.from(
    document.querySelectorAll<HTMLButtonElement>("[role='menuitem'][aria-haspopup]"),
  );
}

async function openHelpMenu(): Promise<HTMLLIElement> {
  const help = menuTriggers()[6];
  expect(help?.textContent).toBe("Help");
  help.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
  await flush();
  const item = Array.from(document.querySelectorAll<HTMLLIElement>("li[role='menuitem']")).find(
    (li) => li.textContent?.includes("Open local help"),
  );
  expect(item, "help.open_local menu item must render").toBeTruthy();
  return item!;
}

function pressF1(): void {
  window.dispatchEvent(
    new KeyboardEvent("keydown", { key: "F1", bubbles: true, cancelable: true }),
  );
}

describe("installed help wiring (App shell)", () => {
  let app: { root: HTMLElement; cleanup: () => void };

  afterEach(() => {
    document.head.querySelector('meta[name="900db-help"]')?.remove();
    app.cleanup();
    document.body.innerHTML = "";
    vi.unstubAllGlobals();
    ipc.openHelp.mockClear();
  });

  it.each([true, false])("packaged F1 needs no fetch, help installed %s", async (installed) => {
    const meta = document.createElement("meta");
    meta.name = "900db-help";
    meta.content = installed ? "[]" : "";
    document.head.append(meta);
    const fetchMock = stubFetch(() => Promise.resolve({ ok: !installed }));
    app = mountApp();
    await flush();
    pressF1();
    expect(ipc.openHelp).toHaveBeenCalledTimes(installed ? 1 : 0);
    const item = await openHelpMenu();
    expect(item.getAttribute("aria-disabled")).toBe(String(!installed));
    expect(fetchMock).not.toHaveBeenCalled();
  });

  it("probe success: help.open_local is enabled and dispatches to openHelp", async () => {
    stubFetch(() => Promise.resolve({ ok: true }));
    app = mountApp();
    await flush();

    const item = await openHelpMenu();
    expect(item.getAttribute("aria-disabled")).toBe("false");
    ipc.openHelp.mockClear();
    item.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    expect(ipc.openHelp).toHaveBeenCalledTimes(1);
  });

  it("probe failure (fetch rejects): item disabled with the honest reason and F1 is inert", async () => {
    stubFetch(() => Promise.reject(new Error("synthetic offline failure")));
    app = mountApp();
    await flush();

    const item = await openHelpMenu();
    expect(item.getAttribute("aria-disabled")).toBe("true");
    const reason = item.querySelector(".reason")?.textContent ?? "";
    expect(reason).toBe("Help package is not installed.");

    pressF1();
    expect(ipc.openHelp).not.toHaveBeenCalled();
  });

  it("probe finds no package (non-ok response): item disabled", async () => {
    stubFetch(() => Promise.resolve({ ok: false }));
    app = mountApp();
    await flush();

    const item = await openHelpMenu();
    expect(item.getAttribute("aria-disabled")).toBe("true");
    expect(item.querySelector(".reason")?.textContent).toBe("Help package is not installed.");
  });

  it("F1 opens help via the same path when the package is installed", async () => {
    stubFetch(() => Promise.resolve({ ok: true }));
    app = mountApp();
    await flush();

    ipc.openHelp.mockClear();
    pressF1();
    expect(ipc.openHelp).toHaveBeenCalledTimes(1);
  });

  it("menu interaction performs no fetch beyond the startup probe + one help-index fetch", async () => {
    const fetchMock = stubFetch(() => Promise.resolve({ ok: true }));
    app = mountApp();
    await flush();
    // SPRINT-021: a successful probe additionally fetches the local search
    // index ONCE for the palette topic cache (the stub has no json(), so the
    // mapping fails honestly to an empty cache).
    expect(fetchMock).toHaveBeenCalledTimes(2);
    expect(fetchMock).toHaveBeenNthCalledWith(1, "help/index.html");
    expect(fetchMock).toHaveBeenNthCalledWith(2, "help/search/search_index.json");

    // Open the Help menu, click the enabled item, press F1/F6/F10 — the
    // cached-only discovery contract means none of this fetches again.
    const item = await openHelpMenu();
    item.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    pressF1();
    window.dispatchEvent(
      new KeyboardEvent("keydown", { key: "F6", bubbles: true, cancelable: true }),
    );
    window.dispatchEvent(
      new KeyboardEvent("keydown", { key: "F10", bubbles: true, cancelable: true }),
    );
    await flush();
    expect(fetchMock).toHaveBeenCalledTimes(2);
  });
});
