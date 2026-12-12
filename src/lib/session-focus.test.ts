// @vitest-environment happy-dom

import { mount, tick, unmount } from "svelte";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import App from "../App.svelte";
import { closeSession, connectSqlite, discover, loadDraft, type ConnectOutcome } from "./ipc";

vi.mock("./ipc");

function connected(id: string): ConnectOutcome {
  return { status: "connected", session: { session_id: id, engine: "sqlite", read_only: true } };
}

function button(label: string): HTMLButtonElement {
  return Array.from(document.querySelectorAll("button")).find(
    (candidate) => candidate.textContent?.trim() === label,
  )!;
}

function shortcut(key: string) {
  window.dispatchEvent(new KeyboardEvent("keydown", { key, ctrlKey: true, cancelable: true }));
}

function settle(): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, 0));
}

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (error: Error) => void;
  const promise = new Promise<T>((accept, fail) => {
    resolve = accept;
    reject = fail;
  });
  return { promise, resolve, reject };
}

async function start(button: HTMLButtonElement) {
  button.focus();
  button.click();
  // Chromium blurs the newly disabled button. happy-dom needs an explicit
  // blur before the disabled state takes effect.
  button.blur();
  await tick();
  expect(button.disabled).toBe(true);
  expect(document.activeElement).toBe(document.body);
}

async function open() {
  vi.mocked(connectSqlite).mockResolvedValueOnce(connected("one"));
  const opener = button("Open SQLite Database");
  opener.focus();
  opener.click();
  await settle();
}

let app: ReturnType<typeof mount>;

beforeEach(() => {
  vi.stubGlobal("fetch", async () => ({ ok: false }));
  vi.mocked(discover).mockResolvedValue({ objects: [], truncated: false });
  vi.mocked(loadDraft).mockResolvedValue(null);
  app = mount(App, { target: document.body });
});

afterEach(async () => {
  await unmount(app);
  vi.unstubAllGlobals();
  vi.resetAllMocks();
});

describe("SQLite session focus", () => {
  it("focuses the workspace when opened and the open button after disconnect", async () => {
    await open();
    expect(document.activeElement).toBe(document.querySelector("main.main"));
    const close = button("Disconnect");
    close.focus();
    close.click();
    await settle();
    expect(document.activeElement).toBe(button("Open SQLite Database"));
  });

  it.each(["cancel", "failure"])("restores Open after picker %s", async (outcome) => {
    const pending = deferred<ConnectOutcome>();
    vi.mocked(connectSqlite).mockReturnValueOnce(pending.promise);
    const opener = button("Open SQLite Database");
    await start(opener);
    if (outcome === "cancel") pending.resolve({ status: "cancelled" });
    else pending.reject(new Error());
    await settle();
    expect(opener.disabled).toBe(false);
    expect(document.activeElement).toBe(opener);
  });

  it("restores Disconnect when the session stays open after a failed close", async () => {
    await open();
    const pending = deferred<void>();
    vi.mocked(closeSession).mockReturnValueOnce(pending.promise);
    const close = button("Disconnect");
    await start(close);
    pending.reject(new Error());
    await settle();
    expect(close.disabled).toBe(false);
    expect(document.activeElement).toBe(close);
  });

  it("keeps the editor on Mod+O cancellation and recovers when its session is replaced", async () => {
    await open();
    const editor = document.querySelector<HTMLTextAreaElement>("textarea.sql")!;
    editor.focus();
    vi.mocked(connectSqlite).mockResolvedValueOnce({ status: "cancelled" });
    shortcut("o");
    await settle();
    expect(document.activeElement).toBe(editor);
    vi.mocked(connectSqlite).mockResolvedValueOnce(connected("two"));
    shortcut("o");
    await settle();
    expect(editor.isConnected).toBe(false);
    expect(document.activeElement).toBe(document.querySelector("main.main"));
  });

  it.each(["Open SQLite Database", "File"])(
    "keeps the palette focused on picker cancellation, then returns to %s on Escape",
    async (label) => {
      const pending = deferred<ConnectOutcome>();
      vi.mocked(connectSqlite).mockReturnValueOnce(pending.promise);
      await start(button("Open SQLite Database"));
      // The palette either saves body (Open was disabled) or a valid new target.
      if (label === "File") button("File").focus();
      shortcut("k");
      await settle();
      const search = document.querySelector('[aria-label="Command palette"] input')!;
      expect(document.activeElement).toBe(search);
      pending.resolve({ status: "cancelled" });
      await settle();
      expect(document.activeElement).toBe(search);
      search.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
      await settle();
      expect(document.activeElement).toBe(button(label));
    },
  );

  it("preserves focus moved into the menu bar while opening", async () => {
    const pending = deferred<ConnectOutcome>();
    vi.mocked(connectSqlite).mockReturnValueOnce(pending.promise);
    await start(button("Open SQLite Database"));
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "F10", cancelable: true }));
    await settle();
    const file = button("File");
    expect(document.activeElement).toBe(file);
    pending.resolve(connected("one"));
    await settle();
    expect(document.activeElement).toBe(file);
  });
});
