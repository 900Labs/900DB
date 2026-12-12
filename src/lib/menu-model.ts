// Application menu model — a typed, fail-closed renderer mirror of the native
// command registry's availability semantics for the implemented MVP subset.
//
// Command IDs are copied VERBATIM from the native command registry's MVP
// inventory (see the authoritative source referenced in the checked-in test
// `menu-model.test.ts`). The seven-menu taxonomy (File/Edit/Database/Query/
// Data/View/Help) matches DEC-0011; there is intentionally NO generic "Tools"
// menu.
//
// The `availability()` function mirrors the M0-12 evaluator's fail-closed
// algorithm for the small context this renderer tracks (connection state and
// active-operation state). Unknown / unsupported commands are always disabled
// with a safe, non-secret reason. Reasons never contain secrets, file paths,
// query text, or identifiers.

export type MenuId = "file" | "edit" | "database" | "query" | "data" | "view" | "help";

export const MENUS: MenuId[] = [
  "file",
  "edit",
  "database",
  "query",
  "data",
  "view",
  "help",
];

export const MENU_LABELS: Record<MenuId, string> = {
  file: "File",
  edit: "Edit",
  database: "Database",
  query: "Query",
  data: "Data",
  view: "View",
  help: "Help",
};

export interface MenuItem {
  id: string;
  label: string;
  shortcut?: string;
}

export interface Menu {
  id: MenuId;
  label: string;
  items: MenuItem[];
}

export interface ItemState {
  enabled: boolean;
  reason?: string;
}

/**
 * Session write mode, from the native `SessionInfo` (`read_only` flag) — the
 * single source of truth the status badge displays.
 */
export type SessionMode = "read-only" | "read-write";

export interface AvailabilityContext {
  connected: boolean;
  hasActiveOperation: boolean;
  sessionClosing?: boolean;
  queryReady?: boolean;
  /**
   * Whether the embedded offline help package is installed (probed once at
   * startup via a same-origin bundle fetch; cached). Gates `help.open_local`
   * only — the command is app-level and never requires a connection.
   */
  helpInstalled: boolean;
  /**
   * Whether a navigator object is currently selected. Gates the `object.*`
   * target commands (they act on the selected object); applies uniformly to
   * the menus, palette, and context menus.
   */
  hasSelectedObject: boolean;
  /**
   * Whether a browse tab is open on a table/view. Gates Data paging/filter
   * commands so they stay disabled on the query tab.
   */
  hasBrowseTab?: boolean;
  browsePosition?: { previous: boolean; next: boolean };
  /**
   * Whether a copy target exists (a focused results-grid cell or a selected
   * object). Gates `edit.copy`.
   */
  copyTargetAvailable: boolean;
  /**
   * Whether a context-menu target (a focused navigator object treeitem or a
   * focused results data cell) currently owns keyboard focus. Gates
   * `view.context_menu` — the View-menu/palette dispatch of the same menu
   * the Shift+F10 accelerator opens on those targets.
   */
  contextMenuTargetAvailable: boolean;
  /**
   * Whether the query workspace currently holds a result (completed or
   * stale). Gates `query.clear_result`; absent means no result (fail
   * closed).
   */
  hasQueryResult?: boolean;
  /**
   * Whether a results-grid CELL currently owns focus (the SPRINT-027 focus
   * tracking — cell targets only, never tree objects or the editor). Gates
   * the `data.copy_*` value forms and `data.inspect_value`; absent means no
   * cell focus (fail closed).
   */
  resultsCellFocused?: boolean;
  /**
   * Which workspace surface is showing. Gates export: Browse cannot export
   * in this build. Absent means query (fail open for the existing tests
   * and for surfaces that are not the Browse tab).
   */
  workspaceTab?: "query" | "browse";
  /**
   * The live session write mode. Absent when unknown (disconnected or not
   * yet reported): the session-mode commands then fail closed.
   */
  sessionMode?: SessionMode;
}

const REASON_DISCONNECTED = "Connect to a database first.";
const REASON_NO_OPERATION = "No active operation.";
const REASON_BUSY = "Another operation is using this session.";
const REASON_SESSION_CLOSING = "The session is closing.";
const REASON_NOT_IMPLEMENTED = "Not available in this build.";
const REASON_UNKNOWN = "Unknown command.";
const REASON_HELP_NOT_INSTALLED = "Help package is not installed.";
const REASON_NO_SELECTED_OBJECT = "Select an object first.";
const REASON_NO_BROWSE_TAB = "Open a browse tab first.";
const REASON_NO_PREVIOUS_PAGE = "There is no previous page.";
const REASON_NO_NEXT_PAGE = "There is no next page.";
const REASON_NO_COPY_TARGET = "No focused value to copy.";
const REASON_NO_CONTEXT_TARGET = "Focus an object or result cell first.";
const REASON_ALREADY_WRITE = "Write mode is already enabled for this session.";
const REASON_ALREADY_READ_ONLY = "The session is already read-only.";
const REASON_MODE_UNKNOWN = "Session safety mode is unknown.";
const REASON_ACTIVITY_DISCONNECTED = "Connect to a database to see activity.";
const REASON_NO_RESULT = "Run a query first.";
const REASON_NO_CELL = "Focus a result cell first.";
const REASON_EXPORT_BROWSE = "Export from Browse is not available.";

// Per-command overrides for the disconnected reason where the shared string
// would be less honest about what the command surfaces.
const DISCONNECT_REASONS: Record<string, string> = {
  "view.toggle_activity": REASON_ACTIVITY_DISCONNECTED,
};

const HAS_PATH_OR_SLASH = /[\\/]/;

function isSafeReason(reason: string): boolean {
  return !HAS_PATH_OR_SLASH.test(reason);
}

function disabled(reason: string): ItemState {
  if (!isSafeReason(reason)) {
    return { enabled: false, reason: REASON_UNKNOWN };
  }
  return { enabled: false, reason };
}

function enabled(): ItemState {
  return { enabled: true };
}

export const MENU_MODEL: Menu[] = [
  {
    id: "file",
    label: "File",
    items: [
      { id: "file.new_connection", label: "New connection", shortcut: "Mod+N" },
      { id: "file.open_sqlite", label: "Open SQLite database…", shortcut: "Mod+O" },
      { id: "file.close_session", label: "Close session" },
      { id: "file.close_tab", label: "Blank query", shortcut: "Mod+W" },
      { id: "file.export_scope", label: "Export query SQL…", shortcut: "Mod+Shift+E" },
      { id: "app.settings", label: "Settings…" },
      { id: "app.quit", label: "Quit" },
    ],
  },
  {
    id: "edit",
    label: "Edit",
    items: [
      { id: "edit.undo", label: "Undo" },
      { id: "edit.redo", label: "Redo" },
      { id: "edit.cut", label: "Cut" },
      { id: "edit.copy", label: "Copy" },
      { id: "edit.paste", label: "Paste" },
      { id: "edit.select_all", label: "Select all" },
    ],
  },
  {
    id: "database",
    label: "Database",
    items: [
      { id: "db.connect", label: "Connect…" },
      { id: "db.disconnect", label: "Disconnect" },
      { id: "db.reconnect", label: "Reconnect" },
      { id: "db.test_profile", label: "Test connection" },
      { id: "db.edit_profile", label: "Edit profile…" },
      { id: "db.duplicate_profile", label: "Duplicate profile" },
      { id: "db.remove_profile", label: "Remove profile" },
      { id: "db.refresh_metadata", label: "Refresh metadata" },
      { id: "db.connection_info", label: "Connection info" },
      { id: "db.request_change_session", label: "Request change session" },
      { id: "db.leave_change_session", label: "Leave change session" },
      { id: "object.open", label: "Open object", shortcut: "Enter" },
      { id: "object.copy_qualified_name", label: "Copy object name" },
      { id: "object.copy_definition", label: "Copy definition" },
    ],
  },
  {
    id: "query",
    label: "Query",
    items: [
      { id: "query.new", label: "Blank query", shortcut: "Mod+T" },
      { id: "query.run_current", label: "Run current", shortcut: "Mod+Enter" },
      { id: "query.cancel", label: "Cancel", shortcut: "Mod+." },
      { id: "query.clear_result", label: "Clear result" },
      { id: "activity.clear_history", label: "Clear Activity" },
      { id: "query.begin", label: "Begin transaction" },
      { id: "query.commit", label: "Commit" },
      { id: "query.rollback", label: "Rollback" },
    ],
  },
  {
    id: "data",
    label: "Data",
    items: [
      { id: "data.browse", label: "Browse" },
      { id: "data.refresh_page", label: "Refresh page" },
      { id: "data.filter", label: "Filter…" },
      { id: "data.sort", label: "Sort…" },
      { id: "data.reset_view", label: "Reset view" },
      { id: "data.next_page", label: "Next page" },
      { id: "data.previous_page", label: "Previous page" },
      { id: "data.copy_display", label: "Copy display value" },
      { id: "data.copy_raw", label: "Copy raw value" },
      { id: "data.copy_typed", label: "Copy typed value" },
      { id: "data.inspect_value", label: "Inspect value" },
      { id: "data.export_scope", label: "Export query SQL…", shortcut: "Mod+Shift+E" },
    ],
  },
  {
    id: "view",
    label: "View",
    items: [
      { id: "view.command_palette", label: "Command palette", shortcut: "Mod+K" },
      { id: "view.focus_cycle", label: "Cycle focus", shortcut: "F6" },
      { id: "view.context_menu", label: "Context menu", shortcut: "Shift+F10" },
      { id: "view.toggle_navigator", label: "Toggle navigator" },
      { id: "view.toggle_inspector", label: "Toggle inspector" },
      { id: "view.toggle_activity", label: "Toggle activity" },
      { id: "view.find", label: "Find", shortcut: "Mod+F" },
      { id: "view.zoom_in", label: "Zoom in" },
      { id: "view.zoom_out", label: "Zoom out" },
      { id: "view.zoom_reset", label: "Reset zoom" },
      { id: "view.reset_layout", label: "Reset layout" },
    ],
  },
  {
    id: "help",
    label: "Help",
    items: [
      { id: "help.open_local", label: "Open local help", shortcut: "F1" },
      { id: "help.shortcuts", label: "Keyboard shortcuts" },
      { id: "help.privacy", label: "Privacy" },
      { id: "help.diagnostics", label: "Diagnostics" },
      { id: "help.licenses_about", label: "About & licenses" },
    ],
  },
];

// ---------------------------------------------------------------------------
// Implemented-command allowlist. Commands routed to real actions in this
// renderer. Everything else is disabled with a safe reason (fail-closed).
// ---------------------------------------------------------------------------

export const IMPLEMENTED_COMMAND_IDS: ReadonlySet<string> = new Set([
  "file.open_sqlite",
  "file.close_session",
  "file.close_tab",
  "file.export_scope",
  "db.disconnect",
  "app.settings",
  "query.run_current",
  "query.cancel",
  "query.new",
  "query.clear_result",
  "data.export_scope",
  "view.command_palette",
  "view.focus_cycle",
  "view.context_menu",
  "view.toggle_activity",
  "activity.clear_history",
  "help.open_local",
  "object.open",
  "object.copy_qualified_name",
  "db.refresh_metadata",
  "edit.copy",
  "data.copy_display",
  "data.copy_raw",
  "data.copy_typed",
  "data.inspect_value",
  "db.request_change_session",
  "db.leave_change_session",
  "data.browse",
  "data.refresh_page",
  "data.filter",
  "data.sort",
  "data.reset_view",
  "data.next_page",
  "data.previous_page",
]);

// ---------------------------------------------------------------------------
// Per-command session/operation requirements, mirrored from the registry
// descriptors. Only the fields this renderer tracks locally are encoded.
// ---------------------------------------------------------------------------

interface Requirement {
  requiresConnection: boolean;
  operation: "none" | "requiresActive" | "requiresIdle";
}

const REQUIREMENTS: Record<string, Requirement> = {
  "file.new_connection": { requiresConnection: false, operation: "none" },
  "file.open_sqlite": { requiresConnection: false, operation: "none" },
  "file.close_tab": { requiresConnection: false, operation: "none" },
  "file.close_session": { requiresConnection: true, operation: "none" },
  "file.export_scope": { requiresConnection: true, operation: "none" },
  "app.settings": { requiresConnection: false, operation: "none" },
  "app.quit": { requiresConnection: false, operation: "none" },
  "edit.undo": { requiresConnection: false, operation: "none" },
  "edit.redo": { requiresConnection: false, operation: "none" },
  "edit.cut": { requiresConnection: false, operation: "none" },
  "edit.copy": { requiresConnection: false, operation: "none" },
  "edit.paste": { requiresConnection: false, operation: "none" },
  "edit.select_all": { requiresConnection: false, operation: "none" },
  "db.connect": { requiresConnection: false, operation: "none" },
  "db.disconnect": { requiresConnection: true, operation: "none" },
  "db.reconnect": { requiresConnection: false, operation: "none" },
  "db.test_profile": { requiresConnection: false, operation: "none" },
  "db.edit_profile": { requiresConnection: false, operation: "none" },
  "db.duplicate_profile": { requiresConnection: false, operation: "none" },
  "db.remove_profile": { requiresConnection: false, operation: "none" },
  "db.refresh_metadata": { requiresConnection: true, operation: "none" },
  "db.connection_info": { requiresConnection: true, operation: "none" },
  "db.request_change_session": { requiresConnection: true, operation: "none" },
  "db.leave_change_session": { requiresConnection: true, operation: "none" },
  "object.open": { requiresConnection: true, operation: "none" },
  "object.copy_qualified_name": { requiresConnection: true, operation: "none" },
  "object.copy_definition": { requiresConnection: true, operation: "none" },
  // SPRINT-029 mirror deviation (documented): the registry descriptor keeps
  // query.new connected, but this build's single query workspace and its
  // draft exist without a session — a connection gate would over-disable a
  // purely local action. The command never touches the connection.
  "query.new": { requiresConnection: false, operation: "none" },
  "query.run_current": { requiresConnection: true, operation: "requiresIdle" },
  "query.cancel": { requiresConnection: true, operation: "requiresActive" },
  "query.clear_result": { requiresConnection: false, operation: "none" },
  "activity.clear_history": { requiresConnection: true, operation: "none" },
  "query.begin": { requiresConnection: true, operation: "requiresIdle" },
  "query.commit": { requiresConnection: true, operation: "requiresIdle" },
  "query.rollback": { requiresConnection: true, operation: "requiresIdle" },
  "data.browse": { requiresConnection: true, operation: "none" },
  "data.refresh_page": { requiresConnection: true, operation: "none" },
  "data.filter": { requiresConnection: true, operation: "none" },
  "data.sort": { requiresConnection: true, operation: "none" },
  "data.reset_view": { requiresConnection: true, operation: "none" },
  "data.next_page": { requiresConnection: true, operation: "none" },
  "data.previous_page": { requiresConnection: true, operation: "none" },
  "data.inspect_value": { requiresConnection: true, operation: "none" },
  "data.copy_display": { requiresConnection: true, operation: "none" },
  "data.copy_raw": { requiresConnection: true, operation: "none" },
  "data.copy_typed": { requiresConnection: true, operation: "none" },
  "data.export_scope": { requiresConnection: true, operation: "none" },
  "view.command_palette": { requiresConnection: false, operation: "none" },
  "view.focus_cycle": { requiresConnection: false, operation: "none" },
  // Honest connection gate (view.toggle_activity precedent): the registry
  // keeps this local-only, but its targets (tree objects, result cells)
  // exist only with a session, so a disconnected invocation is disabled
  // with the connect-first reason. Target gating only ever disables.
  "view.context_menu": { requiresConnection: true, operation: "none" },
  "view.toggle_navigator": { requiresConnection: false, operation: "none" },
  "view.toggle_inspector": { requiresConnection: false, operation: "none" },
  "view.toggle_activity": { requiresConnection: true, operation: "none" },
  "view.find": { requiresConnection: false, operation: "none" },
  "view.zoom_in": { requiresConnection: false, operation: "none" },
  "view.zoom_out": { requiresConnection: false, operation: "none" },
  "view.zoom_reset": { requiresConnection: false, operation: "none" },
  "view.reset_layout": { requiresConnection: false, operation: "none" },
  "help.open_local": { requiresConnection: false, operation: "none" },
  "help.shortcuts": { requiresConnection: false, operation: "none" },
  "help.privacy": { requiresConnection: false, operation: "none" },
  "help.diagnostics": { requiresConnection: false, operation: "none" },
  "help.licenses_about": { requiresConnection: false, operation: "none" },
};

export function availability(
  commandId: string,
  ctx: AvailabilityContext,
): ItemState {
  const requirement = REQUIREMENTS[commandId];
  if (requirement === undefined) {
    return disabled(REASON_UNKNOWN);
  }
  if (!IMPLEMENTED_COMMAND_IDS.has(commandId)) {
    return disabled(REASON_NOT_IMPLEMENTED);
  }
  if (requirement.requiresConnection && !ctx.connected) {
    return disabled(DISCONNECT_REASONS[commandId] ?? REASON_DISCONNECTED);
  }
  if (
    requirement.operation === "requiresActive" &&
    !ctx.hasActiveOperation
  ) {
    return disabled(REASON_NO_OPERATION);
  }
  if (
    ctx.queryReady === false &&
    (commandId === "query.run_current" || commandId === "file.export_scope" || commandId === "data.export_scope")
  ) {
    return disabled("The query editor is still loading.");
  }
  if ((commandId === "query.run_current" || commandId === "query.cancel") && ctx.sessionClosing) {
    return disabled(REASON_SESSION_CLOSING);
  }
  if (requirement.operation === "requiresIdle" && ctx.hasActiveOperation) {
    return disabled(REASON_BUSY);
  }
  // Session-mode gate (SPRINT-023c): elevation is offered only from a
  // read-only session and leaving only from a read-write session — honest
  // one-way gating per state, mirroring the native supervisor transitions
  // (the native commands remain the authority; this is UI honesty only).
  // An unknown mode fails closed for both.
  if (commandId === "db.request_change_session" && ctx.sessionMode !== "read-only") {
    return disabled(
      ctx.sessionMode === "read-write" ? REASON_ALREADY_WRITE : REASON_MODE_UNKNOWN,
    );
  }
  if (commandId === "db.leave_change_session" && ctx.sessionMode !== "read-write") {
    return disabled(
      ctx.sessionMode === "read-only" ? REASON_ALREADY_READ_ONLY : REASON_MODE_UNKNOWN,
    );
  }
  // Installed-help gate: `help.open_local` is app-level (no connection, no
  // operation requirement) but needs the embedded offline package. Fail
  // closed with a safe reason when it is absent.
  if (commandId === "help.open_local" && !ctx.helpInstalled) {
    return disabled(REASON_HELP_NOT_INSTALLED);
  }
  // Target gates (SPRINT-022): the object commands act on the selected
  // navigator object, and `edit.copy` needs a copy target. These apply
  // uniformly to menus, palette, and context menus — the shared evaluator
  // never lets a context surface enable something another surface disables.
  if (
    (commandId === "object.open" ||
      commandId === "object.copy_qualified_name" ||
      commandId === "object.copy_definition" ||
      commandId === "data.browse") &&
    !ctx.hasSelectedObject
  ) {
    return disabled(REASON_NO_SELECTED_OBJECT);
  }
  const loadsBrowsePage =
    commandId === "data.refresh_page" ||
    commandId === "data.reset_view" ||
    commandId === "data.next_page" ||
    commandId === "data.previous_page";
  if ((loadsBrowsePage || commandId === "data.filter" || commandId === "data.sort") && !ctx.hasBrowseTab) {
    return disabled(REASON_NO_BROWSE_TAB);
  }
  if (loadsBrowsePage) {
    if (ctx.sessionClosing) return disabled(REASON_SESSION_CLOSING);
    if (ctx.hasActiveOperation) return disabled(REASON_BUSY);
  }
  if (commandId === "data.previous_page" && !ctx.browsePosition?.previous) {
    return disabled(REASON_NO_PREVIOUS_PAGE);
  }
  if (commandId === "data.next_page" && !ctx.browsePosition?.next) {
    return disabled(REASON_NO_NEXT_PAGE);
  }
  if (commandId === "edit.copy" && !ctx.copyTargetAvailable) {
    return disabled(REASON_NO_COPY_TARGET);
  }
  // `view.context_menu` (SPRINT-027) needs a target to anchor to: a focused
  // navigator object treeitem or results data cell. The connection gate
  // above runs first, so the disconnected reason wins when both apply.
  if (commandId === "view.context_menu" && !ctx.contextMenuTargetAvailable) {
    return disabled(REASON_NO_CONTEXT_TARGET);
  }
  // SPRINT-029 local command slice. `query.clear_result` acts on a result
  // that exists (completed or stale); the `data.copy_*` value forms and
  // `data.inspect_value` (SPRINT-030) act on a focused results-grid CELL
  // only — tree objects and the editor are not targets for them (the
  // SPRINT-027 focus tracking distinguishes).
  if (commandId === "query.clear_result" && !ctx.hasQueryResult) {
    return disabled(REASON_NO_RESULT);
  }
  if (
    (commandId === "data.copy_display" ||
      commandId === "data.copy_raw" ||
      commandId === "data.copy_typed" ||
      commandId === "data.inspect_value") &&
    !ctx.resultsCellFocused
  ) {
    return disabled(REASON_NO_CELL);
  }
  if (commandId === "file.export_scope" || commandId === "data.export_scope") {
    if (ctx.workspaceTab === "browse") return disabled(REASON_EXPORT_BROWSE);
    if (ctx.sessionClosing) return disabled(REASON_SESSION_CLOSING);
    if (ctx.hasActiveOperation) return disabled(REASON_BUSY);
  }
  return enabled();
}

export function allMenuItemIds(): string[] {
  return MENU_MODEL.flatMap((m) => m.items.map((i) => i.id));
}

// ---------------------------------------------------------------------------
// Palette-consumable flattened command list. The command palette indexes the
// SAME menu structure (registry order), so it can never list a command the
// menus do not — availability is still decided per-open by `availability()`.
// ---------------------------------------------------------------------------

export interface PaletteCommand {
  id: string;
  label: string;
  shortcut?: string;
}

export const PALETTE_COMMANDS: readonly PaletteCommand[] = MENU_MODEL.flatMap(
  (m) => m.items,
);

/**
 * Implemented commands omitted from menus and the palette. They stay in
 * the registry and in `IMPLEMENTED_COMMAND_IDS` so accelerators still work.
 * `file.close_tab` is the Mod+W alias of Blank query.
 */
export const SURFACE_HIDDEN_IDS: ReadonlySet<string> = new Set(["file.close_tab"]);

export function isSurfaceCommand(commandId: string): boolean {
  return IMPLEMENTED_COMMAND_IDS.has(commandId) && !SURFACE_HIDDEN_IDS.has(commandId);
}

export function visibleMenuItems(menu: Menu): MenuItem[] {
  return menu.items.filter((item) => isSurfaceCommand(item.id));
}

export function paletteSurfaceCommands(): PaletteCommand[] {
  return PALETTE_COMMANDS.filter((command) => isSurfaceCommand(command.id));
}