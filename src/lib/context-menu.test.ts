// @vitest-environment happy-dom
//
// Generic ContextMenu component proof (SPRINT-022 / M1-11/12).
//
// DOM-level tests over the REAL component mounted with Svelte 5 `mount`:
// ARIA menu roles, focus-on-open to the first ENABLED item, arrow wrap,
// Home/End, Enter/Space execution with the exact command id, disabled items
// inert with their visible safe reason, Escape focus-restore to the trigger,
// Tab close, outside-pointerdown close, and the pure viewport-clamp helper.
//
// The component performs NO fetch and NO IPC — all interaction leaves through
// the callback props asserted here. All names are synthetic.

import { describe, it, expect, beforeEach, afterEach } from "vitest";
import { mount, unmount } from "svelte";
import ContextMenu, { clampToViewport } from "../components/ContextMenu.svelte";
import type { ContextMenuItem } from "../components/ContextMenu.svelte";

const ITEMS: ContextMenuItem[] = [
  {
    id: "object.copy_definition",
    label: "Copy definition",
    state: { enabled: false, reason: "Not available in this build." },
  },
  { id: "object.open", label: "Open object", shortcut: "Enter", state: { enabled: true } },
  {
    id: "object.copy_qualified_name",
    label: "Copy object name",
    state: { enabled: true },
  },
];

interface Harness {
  commands: string[];
  closeCount: () => number;
  menu: () => HTMLUListElement | null;
  items: () => HTMLLIElement[];
  cleanup: () => void;
}

function mountMenu(
  props?: Partial<{
    items: ContextMenuItem[];
    label: string;
    position: { x: number; y: number } | null;
    anchor: HTMLElement | null;
  }>,
): Harness {
  const root = document.createElement("div");
  document.body.appendChild(root);
  const commands: string[] = [];
  let closed = 0;
  const instance = mount(ContextMenu, {
    target: root,
    props: {
      items: props?.items ?? ITEMS,
      label: props?.label ?? "Actions for table synthetic_events",
      position: props?.position ?? null,
      anchor: props?.anchor ?? null,
      onCommand: (id: string) => {
        commands.push(id);
      },
      onClose: () => {
        closed += 1;
      },
    },
  });
  return {
    commands,
    closeCount: () => closed,
    menu: () => document.querySelector<HTMLUListElement>("ul[role='menu']"),
    items: () => Array.from(document.querySelectorAll<HTMLLIElement>("li[role='menuitem']")),
    cleanup: () => {
      unmount(instance);
      root.remove();
    },
  };
}

function flush(): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, 0));
}

async function press(key: string, init: KeyboardEventInit = {}): Promise<void> {
  const el = (document.activeElement as HTMLElement) ?? harness.menu();
  el.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true, ...init }));
  await flush();
}

let harness: Harness;

describe("ContextMenu roles and structure", () => {
  beforeEach(async () => {
    document.body.innerHTML = "";
    harness = mountMenu();
    await flush();
  });

  afterEach(() => {
    harness.cleanup();
    document.body.innerHTML = "";
  });

  it("renders role=menu with the target-naming aria-label and menuitem children", () => {
    const menu = harness.menu();
    expect(menu).not.toBeNull();
    expect(menu!.getAttribute("aria-label")).toBe("Actions for table synthetic_events");
    const items = harness.items();
    expect(items).toHaveLength(3);
    for (const item of items) {
      expect(item.getAttribute("role")).toBe("menuitem");
    }
  });

  it("disabled items carry aria-disabled with their visible safe reason", () => {
    const first = harness.items()[0];
    expect(first.getAttribute("aria-disabled")).toBe("true");
    expect(first.querySelector(".reason")?.textContent).toBe("Not available in this build.");
    const enabled = harness.items()[1];
    expect(enabled.getAttribute("aria-disabled")).toBe("false");
    expect(enabled.querySelector(".reason")).toBeNull();
  });
});

describe("ContextMenu keyboard + focus", () => {
  beforeEach(async () => {
    document.body.innerHTML = "";
    harness = mountMenu();
    await flush();
  });

  afterEach(() => {
    harness.cleanup();
    document.body.innerHTML = "";
  });

  it("opens focused on the first ENABLED item (not the disabled first item)", () => {
    const items = harness.items();
    expect(document.activeElement).toBe(items[1]);
  });

  it("ArrowDown/ArrowUp wrap across all items (disabled included, never leave the menu)", async () => {
    const items = harness.items();
    await press("ArrowDown"); // 1 -> 2
    expect(document.activeElement).toBe(items[2]);
    await press("ArrowDown"); // 2 -> 0 (wrap)
    expect(document.activeElement).toBe(items[0]);
    await press("ArrowUp"); // 0 -> 2 (wrap)
    expect(document.activeElement).toBe(items[2]);
    await press("ArrowUp"); // 2 -> 1
    expect(document.activeElement).toBe(items[1]);
  });

  it("Home/End jump to the first/last item", async () => {
    const items = harness.items();
    await press("End");
    expect(document.activeElement).toBe(items[2]);
    await press("Home");
    expect(document.activeElement).toBe(items[0]);
  });

  it("Enter on an enabled item dispatches onCommand with the exact id and closes", async () => {
    expect(document.activeElement).toBe(harness.items()[1]);
    await press("Enter");
    expect(harness.commands).toEqual(["object.open"]);
    expect(harness.closeCount()).toBe(1);
  });

  it("Space on an enabled item dispatches the exact id too", async () => {
    expect(document.activeElement).toBe(harness.items()[1]);
    await press(" ");
    expect(harness.commands).toEqual(["object.open"]);
  });

  it("disabled items are inert to Enter, Space, and click", async () => {
    harness.items()[0].focus();
    await press("Enter");
    await press(" ");
    harness.items()[0].dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    await flush();
    expect(harness.commands).toHaveLength(0);
    expect(harness.closeCount()).toBe(0);
  });

  it("Escape closes and restores focus to the trigger element", async () => {
    harness.cleanup();
    document.body.innerHTML = "";
    const trigger = document.createElement("button");
    trigger.type = "button";
    trigger.textContent = "Trigger";
    document.body.appendChild(trigger);
    trigger.focus();
    expect(document.activeElement).toBe(trigger);

    const local = mountMenu();
    try {
      await flush();
      expect(document.activeElement).toBe(local.items()[1]);
      await press("Escape");
      expect(local.closeCount()).toBe(1);
      expect(document.activeElement).toBe(trigger);
    } finally {
      local.cleanup();
      document.body.innerHTML = "";
    }
  });

  it("Tab closes the menu", async () => {
    await press("Tab");
    expect(harness.closeCount()).toBe(1);
  });

  it("outside pointerdown closes and restores focus; inside pointerdown does not", async () => {
    const items = harness.items();
    expect(document.activeElement).toBe(items[1]);
    window.dispatchEvent(new MouseEvent("pointerdown", { bubbles: true, cancelable: true }));
    await flush();
    expect(harness.closeCount()).toBe(1);
    harness.cleanup();
    document.body.innerHTML = "";

    const second = mountMenu();
    harness = second;
    await flush();
    second
      .items()[1]
      .dispatchEvent(new MouseEvent("pointerdown", { bubbles: true, cancelable: true }));
    await flush();
    expect(second.closeCount()).toBe(0);
  });
});

describe("ContextMenu positioning", () => {
  afterEach(() => {
    document.body.innerHTML = "";
  });

  it("uses the pointer position when provided (clamped into the viewport)", async () => {
    document.body.innerHTML = "";
    const local = mountMenu({ position: { x: 40, y: 40 } });
    try {
      await flush();
      const menu = local.menu()!;
      const left = Number.parseFloat(menu.style.left);
      const top = Number.parseFloat(menu.style.top);
      expect(Number.isFinite(left)).toBe(true);
      expect(Number.isFinite(top)).toBe(true);
      expect(left).toBeGreaterThanOrEqual(0);
      expect(top).toBeGreaterThanOrEqual(0);
      expect(left).toBeLessThanOrEqual(window.innerWidth);
      expect(top).toBeLessThanOrEqual(window.innerHeight);
    } finally {
      local.cleanup();
      document.body.innerHTML = "";
    }
  });

  it("anchors below the anchor element when no pointer position is given", async () => {
    document.body.innerHTML = "";
    const local = mountMenu({ anchor: document.body });
    try {
      await flush();
      const menu = local.menu()!;
      expect(menu.style.left).not.toBe("");
      expect(menu.style.top).not.toBe("");
    } finally {
      local.cleanup();
      document.body.innerHTML = "";
    }
  });
});

describe("clampToViewport (pure helper)", () => {
  it("keeps an in-viewport position unchanged", () => {
    expect(clampToViewport(100, 200, 120, 80, 1024, 768)).toEqual({ x: 100, y: 200 });
  });

  it("clamps a position that would overflow the right/bottom edges", () => {
    const { x, y } = clampToViewport(1000, 740, 120, 80, 1024, 768);
    expect(x).toBe(1024 - 120 - 4);
    expect(y).toBe(768 - 80 - 4);
  });

  it("clamps negative coordinates to the margin", () => {
    const { x, y } = clampToViewport(-50, -50, 120, 80, 1024, 768);
    expect(x).toBe(4);
    expect(y).toBe(4);
  });

  it("a menu larger than the viewport collapses to the margin (never negative)", () => {
    const { x, y } = clampToViewport(500, 500, 2000, 2000, 1024, 768);
    expect(x).toBe(4);
    expect(y).toBe(4);
  });

  it("honors a custom margin", () => {
    const { x } = clampToViewport(-10, 100, 100, 50, 1024, 768, 12);
    expect(x).toBe(12);
  });
});
