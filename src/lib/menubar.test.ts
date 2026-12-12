// @vitest-environment happy-dom
import { describe, it, expect, beforeEach, afterEach } from "vitest";
import { mount, unmount } from "svelte";
import MenuBar from "../components/MenuBar.svelte";

interface Harness {
  commands: string[];
  cleanup: () => void;
  root: HTMLElement;
  press: (el: HTMLElement, type: string, init?: KeyboardEventInit) => void;
  click: (el: HTMLElement) => void;
}

function mountHarness(context: {
  connected: boolean;
  hasActiveOperation: boolean;
  helpInstalled: boolean;
  hasSelectedObject: boolean;
  copyTargetAvailable: boolean;
  contextMenuTargetAvailable: boolean;
}): Harness {
  const root = document.createElement("div");
  document.body.appendChild(root);
  const commands: string[] = [];
  const instance = mount(MenuBar, {
    target: root,
    props: {
      context,
      onCommand: (id: string) => {
        commands.push(id);
      },
    },
  });
  const cleanup = () => {
    unmount(instance);
    root.remove();
  };
  const press = (el: HTMLElement, type: string, init: KeyboardEventInit = {}) => {
    const event = new KeyboardEvent(type, {
      bubbles: true,
      cancelable: true,
      ...init,
    });
    el.dispatchEvent(event);
  };
  const click = (el: HTMLElement) => {
    const event = new MouseEvent("click", { bubbles: true, cancelable: true });
    el.dispatchEvent(event);
  };
  return { commands, cleanup, root, press, click };
}

function triggers(): HTMLButtonElement[] {
  return Array.from(
    document.querySelectorAll<HTMLButtonElement>("[role='menuitem'][aria-haspopup]"),
  );
}

function popup(): HTMLUListElement | null {
  return document.querySelector<HTMLUListElement>("ul[role='menu']");
}

function items(): HTMLLIElement[] {
  return Array.from(document.querySelectorAll<HTMLLIElement>("li[role='menuitem']"));
}

describe("MenuBar ARIA + keyboard", () => {
  let harness: Harness;

  beforeEach(() => {
    document.body.innerHTML = "";
    harness = mountHarness({
      connected: true,
      hasActiveOperation: true,
      helpInstalled: true,
      hasSelectedObject: true,
      copyTargetAvailable: true,
      contextMenuTargetAvailable: true,
    });
  });

  afterEach(() => {
    harness.cleanup();
    document.body.innerHTML = "";
  });

  it("renders exactly seven top-level menu triggers with the menubar role", () => {
    expect(document.querySelector("[role='menubar']")).not.toBeNull();
    expect(triggers()).toHaveLength(7);
  });

  it("F10 focuses the first menu trigger", () => {
    const bar = document.querySelector<HTMLElement>("[role='menubar']");
    expect(bar).not.toBeNull();
    const evt = new KeyboardEvent("keydown", {
      key: "F10",
      bubbles: true,
      cancelable: true,
    });
    window.dispatchEvent(evt);
    const first = triggers()[0];
    expect(document.activeElement).toBe(first);
  });

  it("ArrowRight moves between menus with wrapping", () => {
    const first = triggers()[0];
    first.focus();
    harness.press(first, "keydown", { key: "ArrowRight" });
    expect(document.activeElement).toBe(triggers()[1]);
    harness.press(triggers()[1], "keydown", { key: "ArrowRight" });
    expect(document.activeElement).toBe(triggers()[2]);
    const last = triggers()[6];
    last.focus();
    harness.press(last, "keydown", { key: "ArrowRight" });
    expect(document.activeElement).toBe(triggers()[0]);
  });

  it("ArrowLeft wraps in the opposite direction", () => {
    const first = triggers()[0];
    first.focus();
    harness.press(first, "keydown", { key: "ArrowLeft" });
    expect(document.activeElement).toBe(triggers()[6]);
  });

  it("Enter opens the menu (aria-expanded true) and focuses the first item", async () => {
    const first = triggers()[0];
    first.focus();
    harness.press(first, "keydown", { key: "Enter" });
    await Promise.resolve();
    expect(first.getAttribute("aria-expanded")).toBe("true");
    expect(popup()).not.toBeNull();
    const li = items();
    expect(li.length).toBeGreaterThan(0);
    expect(document.activeElement).toBe(li[0]);
  });

  it("Escape closes the menu and restores focus to the trigger", async () => {
    const first = triggers()[0];
    first.focus();
    harness.press(first, "keydown", { key: "Enter" });
    await Promise.resolve();
    const li = items();
    expect(li.length).toBeGreaterThan(0);
    harness.press(li[0], "keydown", { key: "Escape" });
    await Promise.resolve();
    expect(popup()).toBeNull();
    expect(document.activeElement).toBe(first);
  });

  it("disabled items carry aria-disabled and are inert to clicks", async () => {
    const query = triggers()[3];
    query.focus();
    harness.press(query, "keydown", { key: "Enter" });
    await Promise.resolve();
    const li = items();
    const disabled = li.find((el) => el.getAttribute("aria-disabled") === "true");
    expect(disabled, "expected at least one disabled item").toBeTruthy();
    const before = harness.commands.length;
    harness.click(disabled!);
    expect(harness.commands.length).toBe(before);
  });

  it("enabled items dispatch onCommand with their command id", async () => {
    const query = triggers()[3];
    query.focus();
    harness.press(query, "keydown", { key: "Enter" });
    await Promise.resolve();
    const li = items();
    const cancel = li.find((el) => el.textContent?.includes("Cancel"));
    expect(cancel, "expected query.cancel item").toBeTruthy();
    const before = harness.commands.length;
    harness.click(cancel!);
    expect(harness.commands.slice(-1)).toEqual(["query.cancel"]);
    void before;
  });

  it("renders shortcut hint text for items that have one", async () => {
    const query = triggers()[3];
    query.focus();
    harness.press(query, "keydown", { key: "Enter" });
    await Promise.resolve();
    const shortcut = document.querySelector(".shortcut");
    expect(shortcut).not.toBeNull();
    expect(shortcut!.textContent).toBeTruthy();
  });

  it("ArrowDown navigates within the popup", async () => {
    const file = triggers()[0];
    file.focus();
    harness.press(file, "keydown", { key: "Enter" });
    await Promise.resolve();
    const li = items();
    expect(document.activeElement).toBe(li[0]);
    harness.press(li[0], "keydown", { key: "ArrowDown" });
    await Promise.resolve();
    expect(document.activeElement).toBe(li[1]);
  });
});

describe("MenuBar availability mirror", () => {
  let harness: Harness;

  beforeEach(() => {
    document.body.innerHTML = "";
    harness = mountHarness({
      connected: false,
      hasActiveOperation: false,
      helpInstalled: true,
      hasSelectedObject: false,
      copyTargetAvailable: false,
      contextMenuTargetAvailable: false,
    });
  });

  afterEach(() => {
    harness.cleanup();
    document.body.innerHTML = "";
  });

  it("query.cancel is disabled (no active operation) with a reason", async () => {
    const query = triggers()[3];
    query.focus();
    harness.press(query, "keydown", { key: "Enter" });
    await Promise.resolve();
    const li = items();
    const cancel = li.find((el) => el.textContent?.includes("Cancel"));
    expect(cancel).toBeTruthy();
    expect(cancel!.getAttribute("aria-disabled")).toBe("true");
    expect(cancel!.querySelector(".reason")?.textContent).toBeTruthy();
  });

  it("file.close_session is disabled while disconnected with a reason", async () => {
    const file = triggers()[0];
    file.focus();
    harness.press(file, "keydown", { key: "Enter" });
    await Promise.resolve();
    const li = items();
    const close = li.find((el) => el.textContent?.includes("Close session"));
    expect(close).toBeTruthy();
    expect(close!.getAttribute("aria-disabled")).toBe("true");
    expect(close!.querySelector(".reason")?.textContent).toBeTruthy();
  });
});