// @vitest-environment happy-dom
//
// Command palette component proof (SPRINT-021 / M1-11).
//
// DOM-level tests over the REAL component mounted with Svelte 5 `mount`,
// consuming the REAL menu model (`PALETTE_COMMANDS` + `availability`) so the
// palette is proven to share the menu's registry order and availability
// evaluator (no policy fork). The component performs NO fetch and NO IPC —
// all interaction leaves through the callback props asserted here. Helpers
// always flush (setTimeout 0) before assertions: Svelte 5 applies reactive
// DOM updates on a microtask after each dispatched event.

import { describe, it, expect, beforeEach, afterEach } from "vitest";
import { mount, unmount } from "svelte";
import CommandPalette from "../components/CommandPalette.svelte";
import { availability, paletteSurfaceCommands } from "./menu-model";

const SURFACE_COMMANDS = paletteSurfaceCommands();
const SURFACE_COUNT = SURFACE_COMMANDS.length;
import type { AvailabilityContext } from "./menu-model";
import type { ObjectInfo } from "./ipc";

const OBJECTS: ObjectInfo[] = [
  {
    name: "synthetic_events",
    kind: "table",
    columns: [{ name: "id", type_affinity: "integer" }],
  },
  { name: "synthetic_invoices", kind: "view", columns: [] },
];

const TOPICS = [
  { title: "Menus and commands", location: "help/user-guide/menus-and-commands/index.html" },
  { title: "Exports guide", location: "help/user-guide/exports/index.html" },
];

interface Harness {
  commands: string[];
  objectPicks: string[];
  topicPicks: string[];
  closeCount: () => number;
  root: HTMLElement;
  cleanup: () => void;
}

function mountPalette(
  context: AvailabilityContext,
  props?: {
    objects?: ObjectInfo[];
    helpTopics?: { title: string; location: string }[];
  },
): Harness {
  const root = document.createElement("div");
  document.body.appendChild(root);
  const commands: string[] = [];
  const objectPicks: string[] = [];
  const topicPicks: string[] = [];
  let closed = 0;
  const instance = mount(CommandPalette, {
    target: root,
    props: {
      open: true,
      context,
      commands: SURFACE_COMMANDS,
      objects: props?.objects ?? OBJECTS,
      helpTopics: props?.helpTopics ?? TOPICS,
      onCommand: (id: string) => {
        commands.push(id);
      },
      onSelectObject: (name: string) => {
        objectPicks.push(name);
      },
      onSelectHelpTopic: (location: string) => {
        topicPicks.push(location);
      },
      onClose: () => {
        closed += 1;
        // The parent removes a closed palette before focus returns to its invoker.
        void unmount(instance);
      },
    },
  });
  return {
    commands,
    objectPicks,
    topicPicks,
    closeCount: () => closed,
    root,
    cleanup: () => {
      if (!closed) void unmount(instance);
      root.remove();
    },
  };
}

function flush(): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, 0));
}

function input(): HTMLInputElement {
  const el = document.querySelector<HTMLInputElement>("input[role='combobox']");
  expect(el, "palette combobox input must render").toBeTruthy();
  return el!;
}

function options(): HTMLLIElement[] {
  return Array.from(document.querySelectorAll<HTMLLIElement>("li[role='option']"));
}

function headers(): HTMLLIElement[] {
  return Array.from(
    document.querySelectorAll<HTMLLIElement>("li[role='presentation'].group-header"),
  );
}

async function type(text: string): Promise<void> {
  const el = input();
  el.value = text;
  el.dispatchEvent(new Event("input", { bubbles: true }));
  await flush();
}

async function press(key: string, init: KeyboardEventInit = {}): Promise<void> {
  input().dispatchEvent(
    new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true, ...init }),
  );
  await flush();
}

const CONNECTED_IDLE: AvailabilityContext = {
  connected: true,
  hasActiveOperation: false,
  helpInstalled: true,
  hasSelectedObject: true,
  copyTargetAvailable: true,
  contextMenuTargetAvailable: true,
};

const DISCONNECTED: AvailabilityContext = {
  connected: false,
  hasActiveOperation: false,
  helpInstalled: true,
  hasSelectedObject: false,
  copyTargetAvailable: false,
  contextMenuTargetAvailable: false,
};

describe("CommandPalette roles and structure", () => {
  let harness: Harness;

  beforeEach(async () => {
    document.body.innerHTML = "";
    harness = mountPalette(CONNECTED_IDLE);
    await flush();
  });

  afterEach(() => {
    harness.cleanup();
    document.body.innerHTML = "";
  });

  it("renders a modal dialog with combobox + listbox wiring", () => {
    const dialog = document.querySelector(
      "[role='dialog'][aria-modal='true'][aria-label='Command palette']",
    );
    expect(dialog).not.toBeNull();
    const el = input();
    expect(el.getAttribute("aria-expanded")).toBe("true");
    const listboxId = el.getAttribute("aria-controls");
    expect(listboxId).toBe("command-palette-listbox");
    expect(document.querySelector(`[role='listbox']#${listboxId}`)).not.toBeNull();
    expect(el.getAttribute("aria-autocomplete")).toBe("list");
  });

  it("focuses the input on open and keeps focus through arrow keys", async () => {
    expect(document.activeElement).toBe(input());
    await press("ArrowDown");
    await press("ArrowUp");
    await press("End");
    await press("Home");
    expect(document.activeElement).toBe(input());
  });

  it("lists implemented surface commands in registry order plus the three cached groups", () => {
    const opts = options();
    expect(opts).toHaveLength(SURFACE_COUNT + OBJECTS.length + TOPICS.length);
    const labels = opts.slice(0, SURFACE_COUNT).map((o) => o.textContent ?? "");
    const expected = SURFACE_COMMANDS.map((c) => c.label);
    for (let i = 0; i < expected.length; i++) {
      expect(labels[i]).toContain(expected[i]);
    }
    expect(headers().map((h) => h.textContent)).toEqual(["Commands", "Objects", "Help"]);
    expect(labels.some((label) => label.includes("Rollback"))).toBe(false);
    expect(labels.some((label) => label.includes("Close tab"))).toBe(false);
  });

  it("group headers are presentation-only (non-focusable)", () => {
    for (const header of headers()) {
      expect(header.getAttribute("tabindex")).toBeNull();
      expect(header.getAttribute("role")).toBe("presentation");
    }
  });

  it("omits the Objects and Help groups when the caches are empty", async () => {
    document.body.innerHTML = "";
    const empty = mountPalette(CONNECTED_IDLE, { objects: [], helpTopics: [] });
    try {
      await flush();
      expect(headers().map((h) => h.textContent)).toEqual(["Commands"]);
      expect(options()).toHaveLength(SURFACE_COUNT);
    } finally {
      empty.cleanup();
      document.body.innerHTML = "";
    }
  });
});

describe("CommandPalette filtering", () => {
  let harness: Harness;

  beforeEach(async () => {
    document.body.innerHTML = "";
    harness = mountPalette(CONNECTED_IDLE);
    await flush();
  });

  afterEach(() => {
    harness.cleanup();
    document.body.innerHTML = "";
  });

  it("empty query shows every entry", () => {
    expect(options()).toHaveLength(SURFACE_COUNT + OBJECTS.length + TOPICS.length);
  });

  it("filters case-insensitively across commands, objects, and help titles", async () => {
    await type("BLANK QUERY");
    let opts = options();
    expect(opts).toHaveLength(1);
    expect(opts[0].textContent).toContain("Blank query");

    await type("synthetic");
    opts = options();
    expect(opts).toHaveLength(2);

    await type("menus and commands");
    opts = options();
    expect(opts).toHaveLength(1);
    expect(opts[0].textContent).toContain("Menus and commands");
  });

  it("shows the honest empty state for an unmatched query", async () => {
    await type("zzz-no-such-entry");
    expect(options()).toHaveLength(0);
    const listbox = document.querySelector("[role='listbox']");
    expect(listbox?.textContent).toContain("No matches.");
  });
});

describe("CommandPalette keyboard + dispatch", () => {
  let harness: Harness;

  beforeEach(async () => {
    document.body.innerHTML = "";
    harness = mountPalette(CONNECTED_IDLE);
    await flush();
  });

  afterEach(() => {
    harness.cleanup();
    document.body.innerHTML = "";
  });

  it("ArrowDown/ArrowUp wrap and move aria-activedescendant", async () => {
    await type("export");
    const opts = options();
    expect(opts.length).toBeGreaterThanOrEqual(2);
    const el = input();
    expect(el.getAttribute("aria-activedescendant")).toBe(opts[0].id);
    expect(opts[0].getAttribute("aria-selected")).toBe("true");

    await press("ArrowDown");
    expect(el.getAttribute("aria-activedescendant")).toBe(opts[1].id);

    await press("ArrowUp");
    expect(el.getAttribute("aria-activedescendant")).toBe(opts[0].id);

    await press("ArrowUp");
    const all = options();
    expect(el.getAttribute("aria-activedescendant")).toBe(all[all.length - 1].id);
  });

  it("Home/End move to the first/last option", async () => {
    await press("End");
    let opts = options();
    expect(input().getAttribute("aria-activedescendant")).toBe(opts[opts.length - 1].id);
    await press("Home");
    opts = options();
    expect(input().getAttribute("aria-activedescendant")).toBe(opts[0].id);
  });

  it("Enter on an enabled command dispatches onCommand with the exact id", async () => {
    await type("run current");
    expect(options()).toHaveLength(1);
    await press("Enter");
    expect(harness.commands).toEqual(["query.run_current"]);
    expect(harness.closeCount()).toBe(1);
  });

  it("object entries dispatch onSelectObject with the exact name", async () => {
    await type("synthetic_invoices");
    expect(options()).toHaveLength(1);
    await press("Enter");
    expect(harness.objectPicks).toEqual(["synthetic_invoices"]);
    expect(harness.closeCount()).toBe(1);
  });

  it("help entries dispatch onSelectHelpTopic with the exact location", async () => {
    await type("exports guide");
    expect(options()).toHaveLength(1);
    await press("Enter");
    expect(harness.topicPicks).toEqual(["help/user-guide/exports/index.html"]);
    expect(harness.closeCount()).toBe(1);
  });
});

describe("CommandPalette disabled commands (shared availability)", () => {
  let harness: Harness;

  beforeEach(async () => {
    document.body.innerHTML = "";
    // Disconnected context forces connected/unimplemented commands disabled
    // through the SAME evaluator the menus use.
    harness = mountPalette(DISCONNECTED);
    await flush();
  });

  afterEach(() => {
    harness.cleanup();
    document.body.innerHTML = "";
  });

  it("disabled entries show aria-disabled with the menu evaluator's exact reason", async () => {
    await type("run current");
    const opts = options();
    expect(opts).toHaveLength(1);
    expect(opts[0].getAttribute("aria-disabled")).toBe("true");
    const expected = availability("query.run_current", DISCONNECTED);
    expect(expected.enabled).toBe(false);
    expect(opts[0].querySelector(".reason")?.textContent).toBe(expected.reason);
  });

  it("a command disabled for connection state carries the menu's exact reason", async () => {
    await type("close session");
    const opts = options();
    expect(opts).toHaveLength(1);
    expect(opts[0].getAttribute("aria-disabled")).toBe("true");
    expect(opts[0].querySelector(".reason")?.textContent).toBe(
      "Connect to a database first.",
    );
  });

  it("disabled entries are inert to Enter and click", async () => {
    await type("run current");
    const before = harness.commands.length;
    await press("Enter");
    expect(harness.commands.length).toBe(before);
    expect(harness.closeCount()).toBe(0);
    options()[0].dispatchEvent(
      new MouseEvent("click", { bubbles: true, cancelable: true }),
    );
    await flush();
    expect(harness.commands.length).toBe(before);
    expect(harness.closeCount()).toBe(0);
  });
});

describe("CommandPalette view.context_menu (SPRINT-027)", () => {
  afterEach(() => {
    document.body.innerHTML = "";
  });

  it("lists Context menu implemented: enabled with a focused target, exact reasons otherwise", async () => {
    document.body.innerHTML = "";
    const withTarget = mountPalette(CONNECTED_IDLE);
    try {
      await flush();
      await type("context menu");
      const opts = options();
      expect(opts).toHaveLength(1);
      expect(opts[0].getAttribute("aria-disabled")).toBe("false");
      expect(opts[0].querySelector(".reason")).toBeNull();
      await press("Enter");
      expect(withTarget.commands).toEqual(["view.context_menu"]);
      expect(withTarget.closeCount()).toBe(1);
    } finally {
      withTarget.cleanup();
      document.body.innerHTML = "";
    }

    document.body.innerHTML = "";
    const noTarget = mountPalette({
      ...CONNECTED_IDLE,
      contextMenuTargetAvailable: false,
    });
    try {
      await flush();
      await type("context menu");
      const opts = options();
      expect(opts).toHaveLength(1);
      expect(opts[0].getAttribute("aria-disabled")).toBe("true");
      expect(opts[0].querySelector(".reason")?.textContent).toBe(
        "Focus an object or result cell first.",
      );
      await press("Enter");
      expect(noTarget.commands).toEqual([]);
      expect(noTarget.closeCount()).toBe(0);
    } finally {
      noTarget.cleanup();
      document.body.innerHTML = "";
    }

    document.body.innerHTML = "";
    const offline = mountPalette(DISCONNECTED);
    try {
      await flush();
      await type("context menu");
      expect(options()[0].querySelector(".reason")?.textContent).toBe(
        "Connect to a database first.",
      );
    } finally {
      offline.cleanup();
      document.body.innerHTML = "";
    }
  });
});

describe("CommandPalette close + focus restore", () => {
  afterEach(() => {
    document.body.innerHTML = "";
  });

  it("Escape closes and restores focus to the element focused before open", async () => {
    document.body.innerHTML = "";
    const trigger = document.createElement("button");
    trigger.type = "button";
    trigger.textContent = "Trigger";
    document.body.appendChild(trigger);
    trigger.focus();
    expect(document.activeElement).toBe(trigger);

    const harness = mountPalette(CONNECTED_IDLE);
    try {
      await flush();
      expect(document.activeElement).toBe(input());
      await press("Escape");
      expect(harness.closeCount()).toBe(1);
      expect(document.activeElement).toBe(trigger);
    } finally {
      harness.cleanup();
      document.body.innerHTML = "";
    }
  });

  it("Tab closes the palette", async () => {
    document.body.innerHTML = "";
    const harness = mountPalette(CONNECTED_IDLE);
    try {
      await flush();
      await press("Tab");
      expect(harness.closeCount()).toBe(1);
    } finally {
      harness.cleanup();
      document.body.innerHTML = "";
    }
  });
});
