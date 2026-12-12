import { describe, it, expect } from "vitest";
import {
  MENUS,
  MENU_MODEL,
  MENU_LABELS,
  IMPLEMENTED_COMMAND_IDS,
  PALETTE_COMMANDS,
  SURFACE_HIDDEN_IDS,
  availability,
  allMenuItemIds,
  visibleMenuItems,
  paletteSurfaceCommands,
} from "./menu-model";
import type { AvailabilityContext } from "./menu-model";

// authoritative source: crates/core/src/commands.rs (`MVP_COMMANDS`)
const KNOWN_REGISTRY_IDS: readonly string[] = [
  "file.new_connection",
  "file.open_sqlite",
  "file.close_tab",
  "file.close_session",
  "file.export_scope",
  "app.settings",
  "app.quit",
  "edit.undo",
  "edit.redo",
  "edit.cut",
  "edit.copy",
  "edit.paste",
  "edit.select_all",
  "db.connect",
  "db.disconnect",
  "db.reconnect",
  "db.test_profile",
  "db.edit_profile",
  "db.duplicate_profile",
  "db.remove_profile",
  "db.refresh_metadata",
  "db.connection_info",
  "db.request_change_session",
  "db.leave_change_session",
  "object.open",
  "object.copy_qualified_name",
  "object.copy_definition",
  "query.new",
  "query.run_current",
  "query.cancel",
  "query.clear_result",
  "activity.clear_history",
  "query.begin",
  "query.commit",
  "query.rollback",
  "data.browse",
  "data.refresh_page",
  "data.filter",
  "data.sort",
  "data.reset_view",
  "data.next_page",
  "data.previous_page",
  "data.inspect_value",
  "data.copy_display",
  "data.copy_raw",
  "data.copy_typed",
  "data.export_scope",
  "view.command_palette",
  "view.focus_cycle",
  "view.context_menu",
  "view.toggle_navigator",
  "view.toggle_inspector",
  "view.toggle_activity",
  "view.find",
  "view.zoom_in",
  "view.zoom_out",
  "view.zoom_reset",
  "view.reset_layout",
  "help.open_local",
  "help.shortcuts",
  "help.privacy",
  "help.diagnostics",
  "help.licenses_about",
];

const KNOWN_SET = new Set(KNOWN_REGISTRY_IDS);

const PATH_OR_SLASH = /[\\/]/;

function isSafeReason(reason: string | undefined): boolean {
  if (reason === undefined) return true;
  if (reason.length === 0) return false;
  return !PATH_OR_SLASH.test(reason);
}

describe("menu taxonomy", () => {
  it("has exactly seven menus in canonical order and no Tools menu", () => {
    expect(MENUS).toEqual([
      "file",
      "edit",
      "database",
      "query",
      "data",
      "view",
      "help",
    ]);
    expect(MENUS).toHaveLength(7);
    expect(MENUS.includes("tools" as never)).toBe(false);
  });

  it("MENU_MODEL mirrors the canonical order and labels", () => {
    expect(MENU_MODEL.map((m) => m.id)).toEqual(MENUS);
    for (const menu of MENU_MODEL) {
      expect(menu.label).toBe(MENU_LABELS[menu.id]);
    }
  });
});

describe("registry-verbatim command ids", () => {
  it("the checked-in inventory has exactly 63 ids", () => {
    expect(KNOWN_REGISTRY_IDS).toHaveLength(63);
  });

  it("every menu item id exists in the Rust registry inventory", () => {
    const ids = allMenuItemIds();
    for (const id of ids) {
      expect(KNOWN_SET.has(id), `unknown id: ${id}`).toBe(true);
    }
  });

  it("there are no duplicate item ids across the menus", () => {
    const ids = allMenuItemIds();
    expect(new Set(ids).size).toBe(ids.length);
  });

  it("the required subset is present", () => {
    const ids = new Set(allMenuItemIds());
    for (const required of [
      "file.open_sqlite",
      "file.close_session",
      "query.run_current",
      "query.cancel",
      "data.export_scope",
      "view.focus_cycle",
      "help.open_local",
    ]) {
      expect(ids.has(required), `missing required id: ${required}`).toBe(true);
    }
  });
});

describe("availability — fail-closed", () => {
  const disconnected: AvailabilityContext = {
    connected: false,
    hasActiveOperation: false,
    helpInstalled: true,
    hasSelectedObject: false,
    copyTargetAvailable: false,
    contextMenuTargetAvailable: false,
  };
  const connectedIdle: AvailabilityContext = {
    connected: true,
    hasActiveOperation: false,
    helpInstalled: true,
    hasSelectedObject: false,
    copyTargetAvailable: false,
    contextMenuTargetAvailable: false,
  };
  const connectedBusy: AvailabilityContext = {
    connected: true,
    hasActiveOperation: true,
    helpInstalled: true,
    hasSelectedObject: false,
    copyTargetAvailable: false,
    contextMenuTargetAvailable: false,
  };

  it("unknown commands are always disabled", () => {
    const s = availability("does.not.exist", connectedIdle);
    expect(s.enabled).toBe(false);
    expect(s.reason).toBeTruthy();
  });

  it("unimplemented commands are disabled even when connected+idle", () => {
    const s = availability("query.begin", connectedIdle);
    expect(s.enabled).toBe(false);
    expect(s.reason).toBeTruthy();
  });

  it("disconnected blocks connected commands with a reason", () => {
    const s = availability("file.close_session", disconnected);
    expect(s.enabled).toBe(false);
    expect(s.reason).toBeTruthy();
  });

  it("disables both export actions while busy and all execution actions while closing", () => {
    for (const id of ["file.export_scope", "data.export_scope"]) {
      expect(availability(id, connectedBusy).enabled).toBe(false);
      expect(availability(id, { ...connectedIdle, sessionClosing: true }).enabled).toBe(false);
    }
    expect(availability("query.cancel", { ...connectedBusy, sessionClosing: true }).enabled).toBe(false);
    expect(availability("query.run_current", { ...connectedIdle, sessionClosing: true }).enabled).toBe(false);
  });

  it("query.cancel is disabled without an active operation", () => {
    const s = availability("query.cancel", connectedIdle);
    expect(s.enabled).toBe(false);
    expect(s.reason).toBeTruthy();
  });

  it("query.cancel is enabled with an active operation", () => {
    const s = availability("query.cancel", connectedBusy);
    expect(s.enabled).toBe(true);
  });

  it("query.run_current is disabled while an operation is active", () => {
    const s = availability("query.run_current", connectedBusy);
    expect(s.enabled).toBe(false);
    expect(s.reason).toBeTruthy();
  });

  it("query.run_current is enabled when connected and idle", () => {
    const s = availability("query.run_current", connectedIdle);
    expect(s.enabled).toBe(true);
  });

  it("query.run_current is disabled while the session is closing", () => {
    expect(availability("query.run_current", { ...connectedIdle, sessionClosing: true })).toEqual({
      enabled: false,
      reason: "The session is closing.",
    });
  });

  it("implemented local-only commands are enabled regardless of connection", () => {
    expect(availability("file.open_sqlite", disconnected).enabled).toBe(true);
    expect(availability("view.focus_cycle", disconnected).enabled).toBe(true);
  });

  it("connected implemented commands enable when connected and idle", () => {
    expect(availability("file.close_session", connectedIdle).enabled).toBe(true);
    expect(availability("data.export_scope", connectedIdle).enabled).toBe(true);
  });
});

describe("availability — installed help gate", () => {
  const installed: AvailabilityContext = {
    connected: false,
    hasActiveOperation: false,
    helpInstalled: true,
    hasSelectedObject: false,
    copyTargetAvailable: false,
    contextMenuTargetAvailable: false,
  };
  const notInstalled: AvailabilityContext = {
    connected: false,
    hasActiveOperation: false,
    helpInstalled: false,
    hasSelectedObject: false,
    copyTargetAvailable: false,
    contextMenuTargetAvailable: false,
  };

  it("help.open_local is enabled when the help package is installed (no connection needed)", () => {
    const s = availability("help.open_local", installed);
    expect(s.enabled).toBe(true);
    expect(s.reason).toBeUndefined();
  });

  it("help.open_local is disabled with the honest reason when not installed", () => {
    const s = availability("help.open_local", notInstalled);
    expect(s.enabled).toBe(false);
    expect(s.reason).toBe("Help package is not installed.");
  });

  it("the helpInstalled gate flips independently of connection/operation state", () => {
    for (const connected of [false, true]) {
      for (const hasActiveOperation of [false, true]) {
        const ctx: AvailabilityContext = {
          connected,
          hasActiveOperation,
          helpInstalled: true,
          hasSelectedObject: false,
          copyTargetAvailable: false,
          contextMenuTargetAvailable: false,
        };
        expect(availability("help.open_local", ctx).enabled).toBe(true);
        const off: AvailabilityContext = {
          connected,
          hasActiveOperation,
          helpInstalled: false,
          hasSelectedObject: false,
          copyTargetAvailable: false,
          contextMenuTargetAvailable: false,
        };
        const s = availability("help.open_local", off);
        expect(s.enabled).toBe(false);
        expect(s.reason).toBe("Help package is not installed.");
      }
    }
  });

  it("other help.* items stay disabled with reasons regardless of helpInstalled", () => {
    for (const id of ["help.shortcuts", "help.privacy", "help.diagnostics", "help.licenses_about"]) {
      for (const ctx of [installed, notInstalled]) {
        const s = availability(id, ctx);
        expect(s.enabled, `${id} must stay disabled`).toBe(false);
        expect(s.reason, `${id} must carry a reason`).toBeTruthy();
      }
    }
  });
});

describe("reason safety", () => {
  it("no disabled reason leaks a path, slash, or secret", () => {
    const ctxs: AvailabilityContext[] = [
      disconnected(),
      {
        connected: true,
        hasActiveOperation: false,
        helpInstalled: true,
        hasSelectedObject: true,
        copyTargetAvailable: true,
        contextMenuTargetAvailable: false,
      },
      { connected: true, hasActiveOperation: true, helpInstalled: true, hasSelectedObject: true, copyTargetAvailable: true, contextMenuTargetAvailable: true },
      { connected: false, hasActiveOperation: true, helpInstalled: false, hasSelectedObject: false, copyTargetAvailable: false, contextMenuTargetAvailable: false },
      { connected: false, hasActiveOperation: false, helpInstalled: false, hasSelectedObject: false, copyTargetAvailable: false, contextMenuTargetAvailable: false },
      { connected: true, hasActiveOperation: false, helpInstalled: true, hasSelectedObject: false, copyTargetAvailable: false, contextMenuTargetAvailable: false },
      { connected: true, hasActiveOperation: false, helpInstalled: true, hasSelectedObject: false, copyTargetAvailable: true, contextMenuTargetAvailable: true },
    ];
    for (const id of KNOWN_REGISTRY_IDS) {
      for (const ctx of ctxs) {
        const s = availability(id, ctx);
        if (!s.enabled) {
          expect(
            isSafeReason(s.reason),
            `unsafe reason for ${id}: ${s.reason ?? ""}`,
          ).toBe(true);
        }
      }
    }
  });

  function disconnected(): AvailabilityContext {
    return {
      connected: false,
      hasActiveOperation: false,
      helpInstalled: true,
      hasSelectedObject: false,
      copyTargetAvailable: false,
      contextMenuTargetAvailable: false,
    };
  }
});

describe("implemented allowlist", () => {
  it("every implemented id is enabled in at least one realistic context", () => {
    const contexts: AvailabilityContext[] = [
      { connected: false, hasActiveOperation: false, helpInstalled: true, hasSelectedObject: false, copyTargetAvailable: true, contextMenuTargetAvailable: false },
      { connected: true, hasActiveOperation: false, helpInstalled: true, hasSelectedObject: true, copyTargetAvailable: true, contextMenuTargetAvailable: true, hasBrowseTab: true, browsePosition: { previous: true, next: true }, hasQueryResult: true, resultsCellFocused: true },
      { connected: true, hasActiveOperation: true, helpInstalled: true, hasSelectedObject: true, copyTargetAvailable: true, contextMenuTargetAvailable: true, hasQueryResult: true, resultsCellFocused: true },
      {
        connected: true,
        hasActiveOperation: false,
        helpInstalled: true,
        hasSelectedObject: false,
        copyTargetAvailable: false,
        contextMenuTargetAvailable: false,
        sessionMode: "read-only",
      },
      {
        connected: true,
        hasActiveOperation: false,
        helpInstalled: true,
        hasSelectedObject: false,
        copyTargetAvailable: false,
        contextMenuTargetAvailable: false,
        sessionMode: "read-write",
      },
    ];
    for (const id of IMPLEMENTED_COMMAND_IDS) {
      const enabledSomewhere = contexts.some((ctx) => availability(id, ctx).enabled);
      expect(
        enabledSomewhere,
        `implemented id never enables: ${id}`,
      ).toBe(true);
    }
  });
});

describe("session-mode commands (SPRINT-023c)", () => {
  function ctx(overrides: Partial<AvailabilityContext>): AvailabilityContext {
    return {
      connected: false,
      hasActiveOperation: false,
      helpInstalled: true,
      hasSelectedObject: false,
      copyTargetAvailable: false,
      contextMenuTargetAvailable: false,
      ...overrides,
    };
  }

  it("both ids joined the implemented allowlist", () => {
    expect(IMPLEMENTED_COMMAND_IDS.has("db.request_change_session")).toBe(true);
    expect(IMPLEMENTED_COMMAND_IDS.has("db.leave_change_session")).toBe(true);
  });

  it("db.request_change_session: enabled iff connected AND read-only", () => {
    const cases: Array<[boolean, "read-only" | "read-write" | undefined, boolean]> = [
      [false, "read-only", false],
      [false, "read-write", false],
      [true, "read-only", true],
      [true, "read-write", false],
      [true, undefined, false],
    ];
    for (const [connected, sessionMode, expected] of cases) {
      const s = availability("db.request_change_session", ctx({ connected, sessionMode }));
      expect(
        s.enabled,
        `request connected=${connected} mode=${sessionMode}`,
      ).toBe(expected);
    }
  });

  it("db.leave_change_session: enabled iff connected AND read-write", () => {
    const cases: Array<[boolean, "read-only" | "read-write" | undefined, boolean]> = [
      [false, "read-only", false],
      [false, "read-write", false],
      [true, "read-only", false],
      [true, "read-write", true],
      [true, undefined, false],
    ];
    for (const [connected, sessionMode, expected] of cases) {
      const s = availability("db.leave_change_session", ctx({ connected, sessionMode }));
      expect(
        s.enabled,
        `leave connected=${connected} mode=${sessionMode}`,
      ).toBe(expected);
    }
  });

  it("one-way gating carries honest, safe reasons in every state", () => {
    expect(
      availability("db.request_change_session", ctx({ connected: false, sessionMode: "read-only" })).reason,
    ).toBe("Connect to a database first.");
    expect(
      availability("db.request_change_session", ctx({ connected: true, sessionMode: "read-write" })).reason,
    ).toBe("Write mode is already enabled for this session.");
    expect(
      availability("db.leave_change_session", ctx({ connected: true, sessionMode: "read-only" })).reason,
    ).toBe("The session is already read-only.");
    expect(
      availability("db.request_change_session", ctx({ connected: true })).reason,
    ).toBe("Session safety mode is unknown.");
    expect(
      availability("db.leave_change_session", ctx({ connected: true })).reason,
    ).toBe("Session safety mode is unknown.");
  });

  it("busy state never disables the mode pair (no operation conflict — mirrors the registry)", () => {
    const busyRead = ctx({ connected: true, sessionMode: "read-only", hasActiveOperation: true });
    const busyWrite = ctx({ connected: true, sessionMode: "read-write", hasActiveOperation: true });
    expect(availability("db.request_change_session", busyRead).enabled).toBe(true);
    expect(availability("db.leave_change_session", busyWrite).enabled).toBe(true);
  });
});

describe("view.command_palette (SPRINT-021)", () => {
  it("is implemented and enabled in every context (app-level, like view.focus_cycle)", () => {
    for (const connected of [false, true]) {
      for (const hasActiveOperation of [false, true]) {
        for (const helpInstalled of [false, true]) {
          const s = availability("view.command_palette", {
            connected,
            hasActiveOperation,
            helpInstalled,
            hasSelectedObject: false,
            copyTargetAvailable: false,
            contextMenuTargetAvailable: false,
          });
          expect(s.enabled).toBe(true);
          expect(s.reason).toBeUndefined();
        }
      }
    }
  });

  it("PALETTE_COMMANDS mirrors the full 63-command registry order with labels/shortcuts", () => {
    expect(PALETTE_COMMANDS).toHaveLength(63);
    expect(PALETTE_COMMANDS.map((c) => c.id)).toEqual(allMenuItemIds());
    for (const command of PALETTE_COMMANDS) {
      expect(typeof command.label).toBe("string");
      expect(command.label.length).toBeGreaterThan(0);
    }
    const palette = PALETTE_COMMANDS.find((c) => c.id === "view.command_palette");
    expect(palette?.label).toBe("Command palette");
    expect(palette?.shortcut).toBe("Mod+K");
  });
});

describe("context availability fields (SPRINT-022)", () => {
  function ctx(overrides: Partial<AvailabilityContext>): AvailabilityContext {
    return {
      connected: false,
      hasActiveOperation: false,
      helpInstalled: true,
      hasSelectedObject: false,
      copyTargetAvailable: false,
      contextMenuTargetAvailable: false,
      ...overrides,
    };
  }

  it("data.browse is enabled only with a selected object", () => {
    expect(availability("data.browse", ctx({ connected: true, hasSelectedObject: true })).enabled).toBe(
      true,
    );
    expect(availability("data.browse", ctx({ connected: true, hasSelectedObject: false })).reason).toBe(
      "Select an object first.",
    );
  });

  it("browse paging is available only in the visible Browse tab and within page bounds", () => {
    const activeBrowse = ctx({ connected: true, hasBrowseTab: true });
    const first = { ...activeBrowse, browsePosition: { previous: false, next: true } };
    const middle = { ...activeBrowse, browsePosition: { previous: true, next: true } };
    const last = { ...activeBrowse, browsePosition: { previous: true, next: false } };
    const hiddenBrowse = { ...middle, hasBrowseTab: false };

    expect(availability("data.previous_page", first).reason).toBe("There is no previous page.");
    expect(availability("data.next_page", first).enabled).toBe(true);
    expect(availability("data.previous_page", middle).enabled).toBe(true);
    expect(availability("data.next_page", middle).enabled).toBe(true);
    expect(availability("data.previous_page", last).enabled).toBe(true);
    expect(availability("data.next_page", last).reason).toBe("There is no next page.");
    expect(availability("data.next_page", activeBrowse).enabled).toBe(false);
    expect(availability("data.next_page", hiddenBrowse).reason).toBe("Open a browse tab first.");
  });

  it("busy and closing sessions disable Browse page loads while retaining focus commands", () => {
    const activeBrowse = ctx({
      connected: true,
      hasBrowseTab: true,
      browsePosition: { previous: true, next: true },
    });
    const busy = { ...activeBrowse, hasActiveOperation: true };
    const closing = { ...activeBrowse, sessionClosing: true };

    for (const id of ["data.refresh_page", "data.reset_view", "data.next_page", "data.previous_page"]) {
      expect(availability(id, activeBrowse).enabled).toBe(true);
      expect(availability(id, busy).reason).toBe("Another operation is using this session.");
      expect(availability(id, closing).reason).toBe("The session is closing.");
    }
    for (const id of ["data.filter", "data.sort"]) {
      expect(availability(id, busy).enabled).toBe(true);
      expect(availability(id, closing).enabled).toBe(true);
    }
  });

  it("the four context-slice commands joined the implemented allowlist", () => {
    for (const id of [
      "object.open",
      "object.copy_qualified_name",
      "db.refresh_metadata",
      "edit.copy",
    ]) {
      expect(
        IMPLEMENTED_COMMAND_IDS.has(id),
        `expected ${id} to be implemented`,
      ).toBe(true);
    }
  });

  it("object.* gating matrix: enabled iff connected AND an object is selected", () => {
    for (const connected of [false, true]) {
      for (const hasSelectedObject of [false, true]) {
        const context = ctx({ connected, hasSelectedObject });
        for (const id of ["object.open", "object.copy_qualified_name"]) {
          const s = availability(id, context);
          expect(
            s.enabled,
            `${id} connected=${connected} selected=${hasSelectedObject}`,
          ).toBe(connected && hasSelectedObject);
        }
      }
    }
  });

  it("object.* carry the disconnected reason first, then the no-selection reason", () => {
    const disconnected = availability("object.open", ctx({ connected: false, hasSelectedObject: true }));
    expect(disconnected.enabled).toBe(false);
    expect(disconnected.reason).toBe("Connect to a database first.");
    const unselected = availability(
      "object.open",
      ctx({ connected: true, hasSelectedObject: false }),
    );
    expect(unselected.enabled).toBe(false);
    expect(unselected.reason).toBe("Select an object first.");
  });

  it("object.copy_definition stays disabled (not implemented) even with a target", () => {
    const s = availability(
      "object.copy_definition",
      ctx({ connected: true, hasSelectedObject: true }),
    );
    expect(s.enabled).toBe(false);
    expect(s.reason).toBe("Not available in this build.");
  });

  it("edit.copy gating: enabled iff a copy target exists (connection-independent)", () => {
    for (const connected of [false, true]) {
      for (const copyTargetAvailable of [false, true]) {
        const s = availability(
          "edit.copy",
          ctx({ connected, copyTargetAvailable }),
        );
        expect(
          s.enabled,
          `edit.copy connected=${connected} target=${copyTargetAvailable}`,
        ).toBe(copyTargetAvailable);
      }
    }
    expect(
      availability("edit.copy", ctx({ copyTargetAvailable: false })).reason,
    ).toBe("No focused value to copy.");
  });

  it("db.refresh_metadata is enabled iff connected", () => {
    expect(availability("db.refresh_metadata", ctx({ connected: false })).enabled).toBe(false);
    expect(availability("db.refresh_metadata", ctx({ connected: false })).reason).toBe(
      "Connect to a database first.",
    );
    expect(availability("db.refresh_metadata", ctx({ connected: true })).enabled).toBe(true);
  });

  it("new-field gates flip independently of the legacy fields", () => {
    for (const hasSelectedObject of [false, true]) {
      for (const copyTargetAvailable of [false, true]) {
        const context = ctx({ connected: true, hasSelectedObject, copyTargetAvailable });
        expect(availability("object.open", context).enabled).toBe(hasSelectedObject);
        expect(availability("edit.copy", context).enabled).toBe(copyTargetAvailable);
        expect(availability("db.refresh_metadata", context).enabled).toBe(true);
      }
    }
  });

  it("the new target reasons are safe (no paths, slashes, or secret shapes)", () => {
    const gated: Array<[string, AvailabilityContext, string]> = [
      [
        "object.open",
        ctx({ connected: false, hasSelectedObject: true }),
        "Connect to a database first.",
      ],
      ["object.open", ctx({ connected: true, hasSelectedObject: false }), "Select an object first."],
      [
        "object.copy_qualified_name",
        ctx({ connected: false, hasSelectedObject: true }),
        "Connect to a database first.",
      ],
      [
        "object.copy_qualified_name",
        ctx({ connected: true, hasSelectedObject: false }),
        "Select an object first.",
      ],
      ["object.copy_definition", ctx({ connected: true, hasSelectedObject: true }), "Not available in this build."],
      ["edit.copy", ctx({ connected: true, copyTargetAvailable: false }), "No focused value to copy."],
      ["edit.copy", ctx({ connected: false, copyTargetAvailable: false }), "No focused value to copy."],
      ["db.refresh_metadata", ctx({ connected: false }), "Connect to a database first."],
    ];
    for (const [id, context, expectedReason] of gated) {
      const s = availability(id, context);
      expect(s.enabled, `${id} must be disabled in this context`).toBe(false);
      expect(s.reason, `${id} must carry its exact shared reason`).toBe(expectedReason);
      expect(isSafeReason(s.reason), `unsafe reason for ${id}: ${s.reason}`).toBe(true);
    }
  });
});
describe("view.context_menu (SPRINT-027)", () => {
  function ctx(overrides: Partial<AvailabilityContext>): AvailabilityContext {
    return {
      connected: false,
      hasActiveOperation: false,
      helpInstalled: true,
      hasSelectedObject: false,
      copyTargetAvailable: false,
      contextMenuTargetAvailable: false,
      ...overrides,
    };
  }

  it("joined the implemented allowlist", () => {
    expect(IMPLEMENTED_COMMAND_IDS.has("view.context_menu")).toBe(true);
  });

  it("gating matrix: enabled iff connected AND a target owns focus", () => {
    for (const connected of [false, true]) {
      for (const contextMenuTargetAvailable of [false, true]) {
        const s = availability(
          "view.context_menu",
          ctx({ connected, contextMenuTargetAvailable }),
        );
        expect(
          s.enabled,
          `view.context_menu connected=${connected} target=${contextMenuTargetAvailable}`,
        ).toBe(connected && contextMenuTargetAvailable);
      }
    }
  });

  it("connected without a target is disabled with the exact focus reason", () => {
    const s = availability("view.context_menu", ctx({ connected: true }));
    expect(s.enabled).toBe(false);
    expect(s.reason).toBe("Focus an object or result cell first.");
  });

  it("disconnected carries the connection reason first, even with a target flag set", () => {
    const s = availability(
      "view.context_menu",
      ctx({ connected: false, contextMenuTargetAvailable: true }),
    );
    expect(s.enabled).toBe(false);
    expect(s.reason).toBe("Connect to a database first.");
  });
});

describe("persistence UI commands (SPRINT-026b)", () => {
  function ctx(overrides: Partial<AvailabilityContext>): AvailabilityContext {
    return {
      connected: false,
      hasActiveOperation: false,
      helpInstalled: true,
      hasSelectedObject: false,
      copyTargetAvailable: false,
      contextMenuTargetAvailable: false,
      ...overrides,
    };
  }

  it("the three ids joined the implemented allowlist", () => {
    expect(IMPLEMENTED_COMMAND_IDS.has("view.toggle_activity")).toBe(true);
    expect(IMPLEMENTED_COMMAND_IDS.has("app.settings")).toBe(true);
    expect(IMPLEMENTED_COMMAND_IDS.has("activity.clear_history")).toBe(true);
  });

  it("view.toggle_activity: enabled iff connected, with the honest activity reason", () => {
    const disconnected = availability("view.toggle_activity", ctx({ connected: false }));
    expect(disconnected.enabled).toBe(false);
    expect(disconnected.reason).toBe("Connect to a database to see activity.");
    const connected = availability(
      "view.toggle_activity",
      ctx({ connected: true, hasActiveOperation: true }),
    );
    expect(connected.enabled).toBe(true);
    expect(connected.reason).toBeUndefined();
  });

  it("app.settings: enabled always (local-only; no connection/update check)", () => {
    for (const connected of [false, true]) {
      for (const hasActiveOperation of [false, true]) {
        const s = availability("app.settings", ctx({ connected, hasActiveOperation }));
        expect(s.enabled).toBe(true);
        expect(s.reason).toBeUndefined();
      }
    }
  });

  it("activity.clear_history: enabled iff connected (history exists only with executed statements)", () => {
    expect(availability("activity.clear_history", ctx({ connected: false })).enabled).toBe(
      false,
    );
    expect(
      availability("activity.clear_history", ctx({ connected: false })).reason,
    ).toBe("Connect to a database first.");
    expect(
      availability("activity.clear_history", ctx({ connected: true, hasActiveOperation: true }))
        .enabled,
    ).toBe(true);
  });
});

describe("local command slice (SPRINT-029)", () => {
  function ctx(overrides: Partial<AvailabilityContext>): AvailabilityContext {
    return {
      connected: false,
      hasActiveOperation: false,
      helpInstalled: true,
      hasSelectedObject: false,
      copyTargetAvailable: false,
      contextMenuTargetAvailable: false,
      ...overrides,
    };
  }

  it("the six ids joined the implemented allowlist", () => {
    for (const id of [
      "query.clear_result",
      "query.new",
      "file.close_tab",
      "data.copy_display",
      "data.copy_raw",
      "data.copy_typed",
    ]) {
      expect(IMPLEMENTED_COMMAND_IDS.has(id), `expected ${id} implemented`).toBe(true);
    }
  });

  it("query.clear_result: enabled iff a result exists (connection-independent), exact reason otherwise", () => {
    for (const connected of [false, true]) {
      for (const hasQueryResult of [false, true]) {
        const s = availability("query.clear_result", ctx({ connected, hasQueryResult }));
        expect(
          s.enabled,
          `clear_result connected=${connected} result=${hasQueryResult}`,
        ).toBe(hasQueryResult);
      }
    }
    expect(availability("query.clear_result", ctx({ connected: true })).reason).toBe(
      "Run a query first.",
    );
    expect(availability("query.clear_result", ctx({ connected: true, hasActiveOperation: true, hasQueryResult: true })).enabled).toBe(
      true,
    );
  });

  it("query.new / file.close_tab: enabled always in this build (a draft exists without a session)", () => {
    for (const connected of [false, true]) {
      for (const hasActiveOperation of [false, true]) {
        for (const id of ["query.new", "file.close_tab"]) {
          const s = availability(id, ctx({ connected, hasActiveOperation }));
          expect(
            s.enabled,
            `${id} connected=${connected} busy=${hasActiveOperation}`,
          ).toBe(true);
          expect(s.reason).toBeUndefined();
        }
      }
    }
  });

  it("data.copy_* gating matrix: enabled iff connected AND a results-grid cell is focused", () => {
    const ids = ["data.copy_display", "data.copy_raw", "data.copy_typed"];
    for (const id of ids) {
      expect(availability(id, ctx({ connected: true, resultsCellFocused: true })).enabled, `${id} cell focus`).toBe(true);
      expect(availability(id, ctx({ connected: true, resultsCellFocused: false })).enabled, `${id} no cell`).toBe(false);
      expect(availability(id, ctx({ connected: true })).enabled, `${id} absent flag fails closed`).toBe(false);
      expect(availability(id, ctx({ connected: false, resultsCellFocused: true })).enabled, `${id} disconnected`).toBe(false);
    }
  });

  it("the copy ids carry the exact reasons (focus first, then connection)", () => {
    expect(availability("data.copy_raw", ctx({ connected: true })).reason).toBe(
      "Focus a result cell first.",
    );
    expect(availability("data.copy_typed", ctx({ connected: false })).reason).toBe(
      "Connect to a database first.",
    );
  });

  it("tree-object focus is NOT a copy target (cell-only gating; copyTargetAvailable stays edit.copy's gate)", () => {
    // A focused tree object makes contextMenuTargetAvailable true (and even
    // copyTargetAvailable true for edit.copy) — the value-copy forms must
    // stay disabled with the cell-focus reason.
    const treeFocused = ctx({
      connected: true,
      hasSelectedObject: true,
      copyTargetAvailable: true,
      contextMenuTargetAvailable: true,
      resultsCellFocused: false,
    });
    expect(availability("edit.copy", treeFocused).enabled).toBe(true);
    expect(availability("view.context_menu", treeFocused).enabled).toBe(true);
    for (const id of ["data.copy_display", "data.copy_raw", "data.copy_typed"]) {
      const s = availability(id, treeFocused);
      expect(s.enabled, `${id} must not copy from tree focus`).toBe(false);
      expect(s.reason).toBe("Focus a result cell first.");
    }
  });

  it("palette lists all six (PALETTE_COMMANDS mirrors the menu model)", () => {
    const ids = new Set(PALETTE_COMMANDS.map((c) => c.id));
    for (const id of [
      "query.clear_result",
      "query.new",
      "file.close_tab",
      "data.copy_display",
      "data.copy_raw",
      "data.copy_typed",
    ]) {
      expect(ids.has(id), `palette must list ${id}`).toBe(true);
    }
  });

  it("the File menu places Close Tab after Close Session (SPRINT-029 placement)", () => {
    const file = MENU_MODEL.find((m) => m.id === "file")!;
    const order = file.items.map((i) => i.id);
    expect(order.indexOf("file.close_session")).toBeLessThan(order.indexOf("file.close_tab"));
  });
});

describe("honesty surface (SPRINT-031)", () => {
  function ctx(overrides: Partial<AvailabilityContext> = {}): AvailabilityContext {
    return {
      connected: true,
      hasActiveOperation: false,
      helpInstalled: true,
      hasSelectedObject: true,
      copyTargetAvailable: true,
      contextMenuTargetAvailable: true,
      ...overrides,
    };
  }

  it("query.new is labelled Blank query; file.close_tab is a hidden alias", () => {
    const query = MENU_MODEL.find((m) => m.id === "query")!;
    expect(query.items.find((i) => i.id === "query.new")?.label).toBe("Blank query");
    expect(IMPLEMENTED_COMMAND_IDS.has("file.close_tab")).toBe(true);
    expect(SURFACE_HIDDEN_IDS.has("file.close_tab")).toBe(true);
    const file = MENU_MODEL.find((m) => m.id === "file")!;
    expect(visibleMenuItems(file).some((i) => i.id === "file.close_tab")).toBe(false);
    expect(paletteSurfaceCommands().some((c) => c.id === "file.close_tab")).toBe(false);
    expect(paletteSurfaceCommands().some((c) => c.id === "query.new")).toBe(true);
  });

  it("menus and palette omit unimplemented commands", () => {
    for (const menu of MENU_MODEL) {
      for (const item of visibleMenuItems(menu)) {
        expect(IMPLEMENTED_COMMAND_IDS.has(item.id), item.id).toBe(true);
      }
    }
    expect(paletteSurfaceCommands().some((c) => c.id === "query.begin")).toBe(false);
    expect(paletteSurfaceCommands().some((c) => c.id === "file.new_connection")).toBe(false);
    expect(paletteSurfaceCommands().every((c) => IMPLEMENTED_COMMAND_IDS.has(c.id))).toBe(true);
  });

  it("export is labelled Export query SQL and disables on the Browse tab", () => {
    expect(MENU_MODEL.find((m) => m.id === "file")!.items.find((i) => i.id === "file.export_scope")?.label).toBe(
      "Export query SQL…",
    );
    expect(availability("file.export_scope", ctx({ workspaceTab: "query" })).enabled).toBe(true);
    expect(availability("data.export_scope", ctx({ workspaceTab: "query" })).enabled).toBe(true);
    expect(availability("file.export_scope", ctx()).enabled).toBe(true);
    const browseFile = availability("file.export_scope", ctx({ workspaceTab: "browse" }));
    const browseData = availability("data.export_scope", ctx({ workspaceTab: "browse" }));
    expect(browseFile.enabled).toBe(false);
    expect(browseFile.reason).toBe("Export from Browse is not available.");
    expect(browseData.enabled).toBe(false);
    expect(browseData.reason).toBe("Export from Browse is not available.");
  });
});
