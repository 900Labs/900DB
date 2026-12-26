<script lang="ts">
  import { modalSurface, cycleDialog } from "./lib/modal";
  import { onDestroy, tick, untrack } from "svelte";
  import { isTauri } from "@tauri-apps/api/core";
  import { createDraftWriter } from "./lib/draft-writer";
  import { RENDERER_BOUNDARY_VERSION } from "./app/boundary";
  import ConnectScreen from "./components/ConnectScreen.svelte";
  import BrowseSidebar from "./components/BrowseSidebar.svelte";
  import BrowsePanel from "./components/BrowsePanel.svelte";
  import QueryPanel from "./components/QueryPanel.svelte";
  import MenuBar from "./components/MenuBar.svelte";
  import CommandPalette from "./components/CommandPalette.svelte";
  import ContextMenu from "./components/ContextMenu.svelte";
  import type { ContextMenuItem } from "./components/ContextMenu.svelte";
  import {
    connectSqlite,
    closeSession,
    openHelp,
    requestChangeSession,
    leaveChangeSession,
    loadDraft,
    watchDraftShutdown,
    resolveDraftShutdown,
    clearHistory,
  } from "./lib/ipc";
  import type { ObjectInfo, SessionInfo } from "./lib/ipc";
  import type { DbValue } from "./lib/dbvalue";
  import { copyDisplayText, copyRawText, copyTypedText } from "./lib/copy-forms";
  import type { CopyOutcome } from "./lib/copy-forms";
  import { cycleFocus, focusFirstIn } from "./lib/focus-regions";
  import { PALETTE_COMMANDS, availability, paletteSurfaceCommands } from "./lib/menu-model";
  import type { PaletteCommand } from "./lib/menu-model";
  import { copyText } from "./lib/copy";
  import type { FocusedCell } from "./lib/results-grid";
  import ActivityPanel from "./components/ActivityPanel.svelte";
  import SettingsDialog from "./components/SettingsDialog.svelte";
  import ValueInspector from "./components/ValueInspector.svelte";

  interface HelpTopic {
    title: string;
    location: string;
  }

  // Bounded help-topic cache: at most this many titles from the local search
  // index ever enter renderer state.
  const HELP_TOPIC_CAP = 500;

  // Transient statusbar message lifetime (ms). The message is a fixed string
  // — never cell values, query text, or object data.
  const STATUS_MESSAGE_MS = 4000;

  // Context-menu item lists. Items resolve through the SAME `availability()`
  // evaluator as the menus/palette; labels/shortcuts come from the shared
  // registry mirror so no surface can relabel a command.
  const OBJECT_MENU_IDS = [
    "object.open",
    "object.copy_qualified_name",
    "db.refresh_metadata",
  ] as const;

  const GRID_MENU_IDS = [
    "edit.copy",
    "data.copy_display",
    "data.copy_raw",
    "data.copy_typed",
    "data.inspect_value",
    "data.export_scope",
  ] as const;

  const COMMAND_META: ReadonlyMap<string, PaletteCommand> = new Map(
    PALETTE_COMMANDS.map((command) => [command.id, command]),
  );

  interface ActiveContextMenu {
    kind: "object" | "grid";
    label: string;
    targetName: string | null;
    anchor: HTMLElement | null;
    position: { x: number; y: number } | null;
  }

  let session = $state<SessionInfo | null>(null);
  let selected = $state<ObjectInfo | null>(null);
  let connecting = $state(false);
  let disconnecting = $state(false);
  let changingMode = $state(false);
  let connectError = $state<string | null>(null);
  let queryPanel: QueryPanel | null = $state(null);
  let browsePanel: BrowsePanel | null = $state(null);
  let workspaceTab = $state<"query" | "browse">("query");
  let browseTarget = $state<ObjectInfo | null>(null);
  let blockedByPage = $state<number | null>(null);
  let menuBar: MenuBar | null = $state(null);
  let sidebar: BrowseSidebar | null = $state(null);
  let helpInstalled = $state(false);
  let paletteOpen = $state(false);
  let cachedObjects = $state<ObjectInfo[]>([]);
  let helpTopics = $state<HelpTopic[]>([]);
  let queryCellActive = $state(false);
  let browseCellActive = $state(false);
  let contextTargetRegion = $state<"tree" | "grid" | null>(null);
  // The most recent results cell that owned real focus (from the same
  // tracker). The value inspector returns focus to it on close: the opening
  // surface (context menu, menubar popup, palette) unmounts mid-transition,
  // so `document.activeElement` at dialog-open time is not reliably the
  // cell.
  let lastFocusedCell: HTMLElement | null = null;
  let contextMenu = $state<ActiveContextMenu | null>(null);
  let statusMessage = $state<string | null>(null);
  let queryAnnouncement = $state("");
  let statusTimer: ReturnType<typeof setTimeout> | null = null;

  // Persistence UI (SPRINT-026b). `draft` holds the restored startup draft
  // and then mirrors every editor change (renderer-local) so a remount after
  // disconnect/reconnect seeds exactly what was typed — restore NEVER
  // executes anything (CMD-010). `historyVersion` is the event-driven
  // refresh signal for the Activity panel and the Settings dialog: bumped
  // after every executed statement and after a clear — no polling anywhere.
  // `draftLoaded` gates the editor mount so the seed is deterministic: the
  // restored text (already in `draft`) can never lose a race against a fast
  // connect, because the QueryPanel captures `initialDraft` exactly once at
  // mount.
  let draft = $state<string | null>(null);
  let draftLoaded = $state(false);
  const draftWriter = createDraftWriter(() => queryPanel?.showOversizeNotice());
  onDestroy(draftWriter.stopTimer);

  let shutdownUnavailable = $state(false);
  let shutdownDialog: HTMLDialogElement;
  let keepEditing = $state<HTMLButtonElement | null>(null);
  let shutdownToken = $state<number | null>(null);
  let cancelledToken: number | null = null;
  let shutdownPhase = $state<"saving" | "failed" | "responding">("saving");
  // The Query empty state identifies the untouched draft restored at startup.
  let draftRestored = $state(false);
  let activityOpen = $state(false);
  let settingsOpen = $state(false);
  let historyVersion = $state(0);

  // SPRINT-029 query-workspace state: whether the query workspace holds a
  // result (gates `query.clear_result`), and the draft-discard confirm for
  // `query.new` / `file.close_tab` (single-tab semantics — both blank the
  // editor, clear the result, and persist the empty draft immediately).
  let queryResultPresent = $state(false);
  let gridCellFocus = $derived(contextTargetRegion === "grid" &&
    (workspaceTab === "browse" ? browseCellActive : queryCellActive && queryResultPresent));
  let discardConfirmOpen = $state(false);
  let discardDialogEl = $state<HTMLElement | null>(null);
  let discardCancelButton = $state<HTMLButtonElement | null>(null);
  let discardSavedFocus: HTMLElement | null = null;

  // SPRINT-030 value inspector: the focused cell the inspector dialog is
  // showing (value + column + 1-based row number), or null when closed.
  // Renderer-local — opening/inspecting/copying performs zero IPC.
  interface InspectorTarget {
    value: DbValue;
    column: string;
    rowIndex: number;
    restoreFocusTo: HTMLElement | null;
  }
  let inspectorTarget = $state<InspectorTarget | null>(null);

  let overlayOpen = $derived(shutdownToken !== null || paletteOpen || settingsOpen || inspectorTarget !== null ||
    discardConfirmOpen || contextMenu !== null);

  // Opening an object can start Browse while Query is still waiting for a
  // reply. Prefer the visible operation, then fall back to the only busy tab.
  let cancelTarget = $derived.by(() => {
    const visible = workspaceTab === "browse" ? browsePanel : queryPanel;
    const background = workspaceTab === "browse" ? queryPanel : browsePanel;
    if (visible?.operationActive()) return visible;
    return background?.operationActive() ? background : null;
  });

  // Keep each request visible across tab switches, independent of temporary
  // status messages and of which operation a new Cancel would target.
  let cancellingBrowse = $derived.by(() => browsePanel?.cancellationPending());
  let queryCancellationStatus = $derived.by(() => queryPanel?.cancellationStatus() ?? "");

  let availabilityContext = $derived.by(() => ({
    connected: session !== null,
    hasActiveOperation: cancelTarget !== null,
    sessionClosing: disconnecting,
    queryReady: queryPanel !== null,
    helpInstalled,
    hasSelectedObject: selected !== null,
    hasBrowseTab: browseTarget !== null && workspaceTab === "browse",
    browsePosition: browsePanel?.pagePosition(),
    copyTargetAvailable: gridCellFocus || selected !== null,
    contextMenuTargetAvailable: contextTargetRegion === "tree" || gridCellFocus,
    hasQueryResult: queryResultPresent,
    resultsCellFocused: gridCellFocus,
    workspaceTab,
    sessionMode:
      session === null ? undefined : session.read_only ? ("read-only" as const) : ("read-write" as const),
  }));

  // The single context menu's items, rebuilt from the shared evaluator.
  // Target gating can only further disable (never enable): the grid menu
  // keeps `data.export_scope` disabled with a reason when no result cell is
  // in focus.
  let contextMenuItems = $derived.by<ContextMenuItem[]>(() => {
    const menu = contextMenu;
    if (menu === null) return [];
    const ids = menu.kind === "object" ? OBJECT_MENU_IDS : GRID_MENU_IDS;
    return ids.map((id) => {
      const meta = COMMAND_META.get(id);
      let state = availability(id, availabilityContext);
      if (
        menu.kind === "grid" &&
        (id === "data.export_scope" || id === "edit.copy") &&
        state.enabled &&
        !gridCellFocus
      ) {
        state = { enabled: false, reason: id === "edit.copy" ? "Focus a result cell first." : "No result to export." };
      }
      return { id, label: meta?.label ?? id, shortcut: meta?.shortcut, state };
    });
  });

  function toMessage(e: unknown): string {
    if (typeof e === "string") return e;
    if (e instanceof Error) return e.message;
    return String(e);
  }

  function isCurrentSession(id: string): boolean {
    return session?.session_id === id;
  }

  // Disabling a session button or removing the workspace can leave focus
  // on the document. Defer the fallback through any chain of dialogs, then
  // let the last dialog restore its own invoker first.
  let pendingFocus = $state.raw<{ invoker: Element | null } | null>(null);
  $effect(() => {
    const request = pendingFocus;
    if (!request || overlayOpen || menuBar?.isOpen() || queryPanel?.isReviewDialogOpen()) return;
    let cancelled = false;
    void tick().then(() => {
      if (cancelled || pendingFocus !== request) return;
      pendingFocus = null;
      if (document.activeElement !== document.body) return;
      const { invoker } = request;
      if (invoker instanceof HTMLElement && invoker.isConnected && invoker !== document.body &&
          !invoker.matches(":disabled") && !invoker.closest("[hidden], [inert]")) {
        invoker.focus();
        if (document.activeElement === invoker) return;
      }
      const main = document.getElementById("main-content");
      if (session === null) focusFirstIn(main);
      else main?.focus();
    });
    return () => { cancelled = true; };
  });

  function announceQueryStatus(id: string, text: string): void {
    if (isCurrentSession(id) && !disconnecting) queryAnnouncement = text;
  }

  function setSession(next: SessionInfo | null): void {
    if (session !== null) void draftWriter.flush();
    session = next;
    selected = null;
    cachedObjects = [];
    browseTarget = null;
    blockedByPage = null;
    workspaceTab = "query";
    changingMode = false;
    queryCellActive = false;
    browseCellActive = false;
    contextTargetRegion = null;
    lastFocusedCell = null;
    contextMenu = null;
    paletteOpen = false;
    queryResultPresent = false;
    discardConfirmOpen = false;
    discardSavedFocus = null;
    inspectorTarget = null;
    statusMessage = null;
    queryAnnouncement = "";
    if (statusTimer !== null) clearTimeout(statusTimer);
    statusTimer = null;
    pendingFocus = { invoker: null };
  }

  // Serialize file opens and closes. Closing one native session must never
  // clear the renderer state of another.
  async function disconnect(): Promise<void> {
    if (session === null || connecting || disconnecting) return;
    const sid = session.session_id;
    const invoker = document.activeElement;
    disconnecting = true;
    queryAnnouncement = "";
    queryPanel?.invalidatePreview();
    try {
      await closeSession(sid);
      if (!isCurrentSession(sid)) return;
      connectError = null;
      setSession(null);
    } catch {
      if (isCurrentSession(sid)) {
        showStatus("Close failed. The native session state could not be confirmed.");
      }
    } finally {
      disconnecting = false;
      if (isCurrentSession(sid)) pendingFocus = { invoker };
    }
  }

  function onSelect(obj: ObjectInfo) {
    selected = obj;
  }

  function openBrowse(obj: ObjectInfo): void {
    if (queryPanel?.isReviewDialogOpen() === true) return;
    // A description can be superseded. A dispatched page still owns the
    // session and must remain reachable by Cancel until it settles.
    const activePage = browsePanel?.pageRequestId();
    if (activePage != null) {
      switchTab("browse");
      if (obj.name !== browseTarget?.name) blockedByPage = activePage;
      return;
    }
    selected = obj;
    browseTarget = obj;
    switchTab("browse");
    sidebar?.selectObject(obj.name);
  }

  function openBrowseByName(name: string): void {
    const obj =
      cachedObjects.find((o) => o.name === name) ??
      (selected?.name === name ? selected : null) ??
      { name, kind: "table", columns: [] };
    openBrowse(obj);
  }

  async function reopenConnection(): Promise<void> {
    if (connecting || disconnecting) return;
    const invoker = document.activeElement;
    connecting = true;
    connectError = null;
    const previousId = session?.session_id;
    try {
      const outcome = await connectSqlite();
      if (outcome.status === "cancelled") return;
      setSession(outcome.session);
      if (previousId !== undefined) {
        try {
          await closeSession(previousId);
        } catch {
          connectError = "Database opened. Could not confirm that the previous session closed.";
        }
      }
    } catch (e) {
      connectError = toMessage(e);
    } finally {
      connecting = false;
      if (session?.session_id === previousId) pendingFocus = { invoker };
    }
  }

  function switchTab(tab: "query" | "browse"): void {
    if (tab === workspaceTab) return;
    if (contextTargetRegion === "grid") contextTargetRegion = null;
    lastFocusedCell = null;
    workspaceTab = tab;
  }

  function revealQueryWorkspace(): void {
    switchTab("query");
  }

  function cancelCurrentOperation(): void {
    if (!availability("query.cancel", availabilityContext).enabled) return;
    void cancelTarget?.cancel();
  }

  function runCurrentQuery(): void {
    const panel = queryPanel;
    if (panel === null || !availability("query.run_current", availabilityContext).enabled) return;
    const fromBrowse = workspaceTab === "browse";
    revealQueryWorkspace();
    if (fromBrowse) {
      queueMicrotask(() => {
        if (workspaceTab === "query" && queryPanel === panel) panel.focusEditor();
      });
    }
    void panel.run();
  }

  function onStatementExecuted(): void {
    historyVersion++;
  }

  function onDraftUsed(): void {
    draftRestored = false;
  }

  function onDraftChange(text: string): void {
    // Mounting the editor after restore or reconnect is not an edit.
    if (text === (untrack(() => draft) ?? "")) return;
    draftRestored = false;
    draft = text;
    draftWriter.edit(text);
  }

  // Load the draft ONCE at startup. The restored text seeds the query editor
  // as a visibly UNEXECUTED draft; a store that is unavailable (or any
  // failure) skips silently — the draft is simply in-memory only and no
  // startup error noise appears. Whatever the outcome, `draftLoaded` flips so
  // the editor mounts against a settled seed.
  async function restoreDraft(): Promise<void> {
    try {
      draft = await loadDraft();
      draftRestored = typeof draft === "string" && draft.length > 0;
    } catch {
      draft = null;
      draftRestored = false;
    } finally {
      draftLoaded = true;
    }
  }

  // The single `activity.clear_history` dispatch shared by the Activity
  // panel's inline confirm, the Settings dialog's Clear-all, the Query menu,
  // and the palette: one IPC clear, an honest transient status, and a
  // history-version bump so every open surface refreshes.
  async function clearActivityHistory(): Promise<void> {
    try {
      await clearHistory();
      historyVersion++;
      showStatus("Activity cleared.");
    } catch (e) {
      showStatus(toMessage(e));
    }
  }

  // SPRINT-023c: the single elevation/leave dispatch shared by the Database
  // menu, the command palette, and the status-bar mode toggle. The native
  // command itself pops the OS-level warning dialog (SPRINT-024 H4) — the
  // renderer adds NO second elevation dialog. Only the originating session
  // can receive the mode change and status from the native response.
  async function changeMode(write: boolean): Promise<void> {
    if (session === null || disconnecting || changingMode) return;
    const sid = session.session_id;
    changingMode = true;
    try {
      const updated = await (write ? requestChangeSession(sid) : leaveChangeSession(sid));
      if (!isCurrentSession(sid) || updated.session_id !== sid) return;
      session = updated;
      showStatus(write ? "Write mode enabled for this session." : "Write mode disabled.");
    } catch (e) {
      if (isCurrentSession(sid)) showStatus(toMessage(e));
    } finally {
      if (isCurrentSession(sid)) changingMode = false;
    }
  }

  // The status-bar mode toggle: read-only → request elevation, read-write →
  // leave. Same dispatch as the menu and palette entries.
  function onModeToggle(): void {
    if (session === null) return;
    void changeMode(session.read_only);
  }

  function prepareReview(): boolean {
    if (overlayOpen || menuBar?.isOpen()) return false;
    revealQueryWorkspace();
    return true;
  }

  function onTabKeydown(event: KeyboardEvent) {
    if (!browseTarget || !["ArrowLeft", "ArrowRight", "Home", "End"].includes(event.key)) return;
    event.preventDefault();
    const query = event.key === "Home" || (event.key !== "End" && workspaceTab === "browse");
    switchTab(query ? "query" : "browse");
    document.getElementById(workspaceTab + "-tab")?.focus();
  }

  // SPRINT-027: which region owns the context-menu target, tracked from
  // real focus via window `focusin`. ActiveElement containment alone cannot
  // answer this at dispatch time: the menubar unmounts its focused popup
  // item BEFORE onCommand runs, so activeElement is transiently body on the
  // View-menu path. The banner (menubar), open menus, and dialogs are
  // transparent to the tracker — they sit BETWEEN the target and the
  // `view.context_menu` dispatch and restore focus when they close — so
  // they never clear the last real target. The navigator's column group is
  // a DOM descendant of the object row, so a "tree" match additionally
  // requires the focus to be OUTSIDE the columns subtree — a focused
  // column leaf must not borrow its enclosing object row's targetability
  // (F1). Any other focus (editor, status bar, column leaves, grid
  // headers) clears the tracker honestly.
  function onWindowFocusIn(event: FocusEvent): void {
    const el = event.target instanceof HTMLElement ? event.target : null;
    if (el === null) return;
    if (
      el.closest("[data-context-target='object']") !== null &&
      el.closest("ul.columns[role='group']") === null
    ) {
      contextTargetRegion = "tree";
    } else {
      const cell = el.closest<HTMLElement>("[data-context-target='cell']");
      if (cell !== null) {
        contextTargetRegion = "grid";
        lastFocusedCell = cell;
      } else if (
        el.closest("[data-region='banner'], [role='menu'], [role='dialog']") === null
      ) {
        contextTargetRegion = null;
      }
    }
  }

  // Context-menu open requests (right-click accelerator or Shift+F10 /
  // ContextMenu key) funnel into ONE active menu instance. Opening is
  // cached-only: both handlers run on local state and never fetch/invoke.
  function onObjectContextMenu(
    obj: ObjectInfo,
    anchor: HTMLElement | null,
    position: { x: number; y: number } | null,
  ): void {
    contextMenu = {
      kind: "object",
      label: `Actions for ${obj.kind} ${obj.name}`,
      targetName: obj.name,
      anchor,
      position,
    };
  }

  function onGridContextMenu(
    anchor: HTMLElement | null,
    position: { x: number; y: number } | null,
  ): void {
    contextMenu = {
      kind: "grid",
      label: "Actions for results grid cell",
      targetName: null,
      anchor,
      position,
    };
  }

  // A virtualized grid may retire its anchor while the menu has focus.
  // Never send Copy to the selected navigator object from a cell menu.
  $effect(() => {
    if (contextMenu?.kind !== "grid" || gridCellFocus) return;
    contextMenu = null;
    queueMicrotask(() => {
      if (document.activeElement !== document.body) return;
      const pane = document.querySelector<HTMLElement>(".workspace-pane:not([hidden])");
      const stop = pane?.querySelector<HTMLElement>('[role="grid"] [tabindex="0"]');
      (stop ?? document.getElementById(workspaceTab + "-tab"))?.focus({ preventScroll: true });
    });
  });

  function onContextMenuCommand(commandId: string): void {
    const menu = contextMenu;
    const target = menu !== null ? menu.targetName : null;
    contextMenu = null;
    if (menu?.kind === "grid" && (!gridCellFocus || !menu.anchor?.isConnected)) return;
    onCommandWithTarget(commandId, target);
  }

  // Transient, bounded statusbar feedback for renderer-local outcomes. The
  // text is a fixed literal — no values, query text, or secrets.
  function showStatus(message: string): void {
    statusMessage = message;
    if (statusTimer !== null) clearTimeout(statusTimer);
    statusTimer = setTimeout(() => {
      statusMessage = null;
      statusTimer = null;
    }, STATUS_MESSAGE_MS);
  }

  async function performCopy(text: string): Promise<void> {
    const ok = await copyText(text);
    showStatus(ok ? "Copied." : "Copy failed.");
  }

  // SPRINT-029: New Query / Close Tab share one dispatch (single-tab
  // semantics). NEVER executes anything and never records history — the
  // only IPC is the immediate best-effort saveDraft(""). Non-empty editor
  // text asks the inline discard confirm first; Cancel (or Escape) leaves
  // editor, result, and draft completely untouched.
  function beginBlankQuery(): void {
    if (discardConfirmOpen) return;
    if (queryPanel?.isReviewDialogOpen() === true) return;
    if (!draftLoaded) return;
    const text = draft ?? "";
    if (text !== "") {
      discardSavedFocus =
        document.activeElement instanceof HTMLElement ? document.activeElement : null;
      discardConfirmOpen = true;
      queueMicrotask(() => discardCancelButton?.focus());
      return;
    }
    performBlankQuery();
  }

  function performBlankQuery(): void {
    discardConfirmOpen = false;
    queryPanel?.blankForNewQuery();
    draft = "";
    draftRestored = false;
    draftWriter.edit("");
    void draftWriter.flush();
    const el = discardSavedFocus;
    discardSavedFocus = null;
    if (el && el.isConnected) queueMicrotask(() => el.focus());
  }

  function cancelDiscardConfirm(): void {
    if (!discardConfirmOpen) return;
    discardConfirmOpen = false;
    const el = discardSavedFocus;
    discardSavedFocus = null;
    if (el && el.isConnected) queueMicrotask(() => el.focus());
  }

  // The discard confirm owns the keyboard while open: Escape always cancels
  // (zero side effects), Tab is trapped between Cancel and Discard, and no
  // key reaches the App-level accelerators underneath.
  function onDiscardConfirmKeydown(event: KeyboardEvent): void {
    event.stopPropagation();
    if (event.key === "Escape") {
      event.preventDefault();
      cancelDiscardConfirm();
      return;
    }
    cycleDialog(event, discardDialogEl);
  }

  // SPRINT-029 value copy forms: renderer-local, zero IPC. The value comes
  // from the focused results-grid cell of the ACTIVE tab only — tree
  // objects are not copy targets for these commands.
  type CopyForm = "display" | "raw" | "typed";

  const COPY_FORM_STATUS: Record<CopyForm, string> = {
    display: "Copied display value.",
    raw: "Copied raw value.",
    typed: "Copied typed value.",
  };

  function focusedCellValue(): DbValue | null {
    if (!gridCellFocus || !lastFocusedCell?.isConnected) return null;
    const panel = workspaceTab === "browse" ? browsePanel : queryPanel;
    return panel?.focusedCellValue() ?? null;
  }

  function focusedCellTarget(): FocusedCell | null {
    if (!gridCellFocus || !lastFocusedCell?.isConnected) return null;
    const panel = workspaceTab === "browse" ? browsePanel : queryPanel;
    return panel?.focusedCellTarget() ?? null;
  }

  function formOutcome(value: DbValue, form: CopyForm): CopyOutcome {
    if (form === "display") return copyDisplayText(value);
    if (form === "raw") return copyRawText(value);
    return copyTypedText(value);
  }

  async function performValueCopy(form: CopyForm): Promise<void> {
    const value = focusedCellValue();
    if (value === null) {
      showStatus("Focus a result cell first.");
      return;
    }
    const outcome = formOutcome(value, form);
    if (!outcome.ok) {
      showStatus(outcome.reason);
      return;
    }
    const ok = await copyText(outcome.text);
    showStatus(ok ? COPY_FORM_STATUS[form] : "Copy failed.");
  }

  // Map the local help search index to palette topics. The index (bundled
  // asset, treated as untrusted input) uses directory locations; each page
  // entry maps to its bundled `help/...index.html` path, which the native
  // `help_open` validator re-checks before any window opens. Anchor-only and
  // home entries are skipped; the cache is capped at HELP_TOPIC_CAP.
  function mapHelpTopics(docs: unknown[]): HelpTopic[] {
    const out: HelpTopic[] = [];
    for (const doc of docs) {
      if (out.length >= HELP_TOPIC_CAP) break;
      if (typeof doc !== "object" || doc === null) continue;
      const location = (doc as { location?: unknown }).location;
      const title = (doc as { title?: unknown }).title;
      if (typeof location !== "string" || typeof title !== "string") continue;
      if (location === "" || location.includes("#")) continue;
      const page = location.endsWith("/")
        ? `help/${location}index.html`
        : location.endsWith(".html")
          ? `help/${location}`
          : null;
      if (page === null) continue;
      out.push({ title, location: page });
    }
    return out;
  }

  // Probe ONCE at startup whether the embedded offline help package is
  // installed (a same-origin fetch of the local bundle asset — never a
  // database or network request), and cache the result in state. When the
  // package is present, fetch the local search index ONCE and cache its page
  // titles for the palette; any failure leaves no help section (honest
  // absence). Palette/menu discovery is cached-only: opening them fetches
  // nothing.
  async function probeHelpInstalled(): Promise<void> {
    try {
      const response = await fetch("help/index.html");
      helpInstalled = response.ok;
    } catch {
      helpInstalled = false;
    }
    if (!helpInstalled) return;
    try {
      const response = await fetch("help/search/search_index.json");
      if (!response.ok) return;
      const index = (await response.json()) as { docs?: unknown };
      if (Array.isArray(index.docs)) {
        helpTopics = mapHelpTopics(index.docs);
      }
    } catch {
      helpTopics = [];
    }
  }

  // The single open-installed-help path shared by the Help menu item, the F1
  // accelerator, and palette help topics. Inert (no IPC) when the package is
  // not installed.
  function openLocalHelp(page?: string): void {
    if (!helpInstalled) return;
    void openHelp(page);
  }

  function onCommand(commandId: string): void {
    onCommandWithTarget(commandId, null);
  }

  function onCommandWithTarget(commandId: string, contextTarget: string | null): void {
    switch (commandId) {
      case "file.open_sqlite":
        void reopenConnection();
        break;
      case "file.close_session":
      case "db.disconnect":
        void disconnect();
        break;
      case "query.run_current":
        runCurrentQuery();
        break;
      case "query.cancel":
        cancelCurrentOperation();
        break;
      case "query.clear_result":
        queryPanel?.clearResult();
        break;
      case "query.new":
      case "file.close_tab":
        beginBlankQuery();
        break;
      case "file.export_scope":
      case "data.export_scope":
        if (workspaceTab === "browse") {
          showStatus("Export from Browse is not available.");
          break;
        }
        void queryPanel?.exportScope();
        break;
      case "view.command_palette":
        paletteOpen = true;
        break;
      case "view.focus_cycle":
        cycleFocus(1);
        break;
      case "view.context_menu": {
        // Same open path as the Shift+F10 accelerator: the tracked target
        // region names the component that owns the focused treeitem/cell.
        // Availability gates the menu entry; this guard is belt-and-braces
        // and stays inert (honest transient status, never an error) when no
        // target can be resolved.
        let opened = false;
        if (contextTargetRegion === "tree") {
          opened = sidebar?.openContextMenuForFocused() ?? false;
        } else if (gridCellFocus) {
          opened =
            workspaceTab === "browse"
              ? (browsePanel?.openContextMenuForFocused() ?? false)
              : (queryPanel?.openContextMenuForFocused() ?? false);
        }
        if (!opened) showStatus("Focus an object or result cell first.");
        break;
      }
      case "view.toggle_activity":
        activityOpen = !activityOpen;
        break;
      case "app.settings":
        settingsOpen = true;
        break;
      case "activity.clear_history":
        void clearActivityHistory();
        break;
      case "help.open_local":
        openLocalHelp();
        break;
      case "object.open":
      case "data.browse": {
        const name = contextTarget ?? selected?.name ?? null;
        if (name !== null) openBrowseByName(name);
        break;
      }
      case "data.refresh_page":
        browsePanel?.refreshPage();
        break;
      case "data.filter":
        browsePanel?.focusFilter();
        break;
      case "data.sort":
        browsePanel?.focusSort();
        break;
      case "data.reset_view":
        browsePanel?.resetView();
        break;
      case "data.next_page":
        browsePanel?.nextPage();
        break;
      case "data.previous_page":
        browsePanel?.previousPage();
        break;
      case "object.copy_qualified_name": {
        const name = contextTarget ?? selected?.name ?? null;
        if (name !== null) void performCopy(name);
        break;
      }
      case "db.refresh_metadata":
        void sidebar?.refreshMetadata();
        break;
      case "db.request_change_session":
        void changeMode(true);
        break;
      case "db.leave_change_session":
        void changeMode(false);
        break;
      case "edit.copy": {
        const value = focusedCellValue();
        if (value !== null) {
          // The shared display form — never denied (uncapped by design).
          const outcome = copyDisplayText(value);
          if (outcome.ok) void performCopy(outcome.text);
          break;
        }
        const name = selected?.name ?? null;
        if (name !== null) void performCopy(name);
        break;
      }
      case "data.copy_display":
        void performValueCopy("display");
        break;
      case "data.copy_raw":
        void performValueCopy("raw");
        break;
      case "data.copy_typed":
        void performValueCopy("typed");
        break;
      case "data.inspect_value": {
        // Same path for the grid context menu, the Data menu, and the
        // palette. Availability gates the entries on focused-cell state;
        // this null guard is belt-and-braces and stays inert (honest
        // transient status, never an error, zero side effects) when no
        // target can be resolved.
        const target = focusedCellTarget();
        if (target === null) {
          showStatus("Focus a result cell first.");
          break;
        }
        inspectorTarget = {
          value: target.value,
          column: target.column,
          rowIndex: target.rowIndex + 1,
          restoreFocusTo: lastFocusedCell,
        };
        break;
      }
      default:
        break;
    }
  }

  // Palette object pick: route through the cached object (never a fresh
  // discover) to the sidebar's existing select + reveal path.
  function onSelectObject(name: string): void {
    const obj = cachedObjects.find((o) => o.name === name);
    if (obj === undefined) return;
    sidebar?.selectObject(name);
  }

  function onSelectHelpTopic(location: string): void {
    openLocalHelp(location);
  }

  function onWindowKeydown(event: KeyboardEvent) {
    if (shutdownToken !== null) {
      cycleDialog(event, shutdownDialog);
      if (event.key === "Escape") {
        event.preventDefault();
        respondToFailure(false);
      } else if (event.ctrlKey || event.metaKey || ["F1", "F6", "F10"].includes(event.key)) {
        event.preventDefault();
      }
      return;
    }
    if (event.defaultPrevented || event.isComposing || paletteOpen) return;
    // While the context menu, the mutation review dialog, the draft-discard
    // confirm, the Settings dialog, or the value inspector is open it owns
    // the keyboard (those components stop key propagation); global
    // accelerators stay inert underneath.
    if (contextMenu !== null) return;
    if (queryPanel?.isReviewDialogOpen() === true) return;
    if (discardConfirmOpen) return;
    if (settingsOpen) return;
    if (inspectorTarget !== null) return;
    if (event.key === "F6") {
      if (menuBar?.isOpen?.() === true) return;
      event.preventDefault();
      if (event.shiftKey) cycleFocus(-1);
      else cycleFocus(1);
    } else if (event.key === "F1") {
      // F1 accelerator for help.open_local — same path as the menu item,
      // inert when the help package is not installed.
      if (menuBar?.isOpen?.() === true) return;
      event.preventDefault();
      openLocalHelp();
    } else if (
      (event.metaKey || event.ctrlKey) &&
      event.key.toLowerCase() === "o" &&
      !event.shiftKey &&
      !event.altKey
    ) {
      if (menuBar?.isOpen?.() === true) return;
      event.preventDefault();
      void reopenConnection();
    } else if (
      (event.metaKey || event.ctrlKey) &&
      event.key === "Enter" &&
      !event.shiftKey &&
      !event.altKey
    ) {
      if (menuBar?.isOpen?.() === true) return;
      event.preventDefault();
      runCurrentQuery();
    } else if (
      (event.metaKey || event.ctrlKey) &&
      event.key === "." &&
      !event.shiftKey &&
      !event.altKey
    ) {
      if (menuBar?.isOpen?.() === true) return;
      event.preventDefault();
      // A held shortcut must not cancel the other tab as the first one stops.
      if (!event.repeat) cancelCurrentOperation();
    } else if (
      (event.metaKey || event.ctrlKey) &&
      event.shiftKey &&
      event.key.toLowerCase() === "e" &&
      !event.altKey
    ) {
      if (menuBar?.isOpen?.() === true) return;
      event.preventDefault();
      if (workspaceTab === "browse") {
        showStatus("Export from Browse is not available.");
        return;
      }
      void queryPanel?.exportScope();
    } else if (
      (event.metaKey || event.ctrlKey) &&
      event.key === "k" &&
      !event.shiftKey &&
      !event.altKey
    ) {
      // Mod+K accelerator for view.command_palette. Ignored while a menubar
      // popup is open (mirroring the F1/F6 rule) and while the palette itself
      // is already open (Escape/Tab are its close paths).
      if (menuBar?.isOpen?.() === true) return;
      if (paletteOpen) return;
      event.preventDefault();
      paletteOpen = true;
    } else if (
      (event.metaKey || event.ctrlKey) &&
      event.key.toLowerCase() === "t" &&
      !event.shiftKey &&
      !event.altKey
    ) {
      // Mod+T accelerator for query.new (single-tab semantics — same
      // dispatch as the Query menu / palette entry).
      if (menuBar?.isOpen?.() === true) return;
      if (paletteOpen) return;
      event.preventDefault();
      beginBlankQuery();
    } else if (
      (event.metaKey || event.ctrlKey) &&
      event.key.toLowerCase() === "w" &&
      !event.shiftKey &&
      !event.altKey
    ) {
      // Mod+W accelerator for file.close_tab (single-tab semantics — same
      // dispatch as query.new in this build).
      if (menuBar?.isOpen?.() === true) return;
      if (paletteOpen) return;
      event.preventDefault();
      beginBlankQuery();
    }
  }

  function focusMain(event: MouseEvent): void {
    event.preventDefault();
    document.getElementById("main-content")?.focus();
  }

  // Use the browser's top layer so even an existing review or settings
  // dialog is inert. Stay modal until the shell actually closes the window.
  async function requestShutdown(token: number): Promise<void> {
    // A repeat may have been queued on the channel before the cancel
    // acknowledgement reached us. Do not reopen an answered prompt.
    if (!Number.isSafeInteger(token) || token <= 0) return;
    if (token === shutdownToken || token === cancelledToken) return;
    shutdownToken = token;
    shutdownPhase = "saving";
    if (!shutdownDialog.open) shutdownDialog.showModal();
    // Include an input event from the current turn before testing dirty state.
    await tick();
    const saved = await draftWriter.flush();
    if (shutdownToken !== token) return;
    if (saved) {
      await answerShutdown(token, true);
    } else {
      shutdownPhase = "failed";
      await tick();
      keepEditing?.focus();
    }
  }

  function respondToFailure(allow: boolean): void {
    if (shutdownToken !== null && shutdownPhase === "failed") {
      void answerShutdown(shutdownToken, allow);
    }
  }

  async function answerShutdown(token: number, allow: boolean): Promise<void> {
    shutdownPhase = "responding";
    try {
      await resolveDraftShutdown(token, allow);
      if (allow) return;
      if (token === shutdownToken) cancelledToken = token;
    } catch {
      if (token === shutdownToken) showStatus("Could not close. Try again.");
    }
    // A fresh Close may already be waiting before the cancel reply arrives.
    if (token !== shutdownToken) return;
    shutdownToken = null;
    shutdownDialog.close();
  }

  async function initializeDraft(): Promise<void> {
    if (isTauri()) {
      try {
        await watchDraftShutdown((token) => void requestShutdown(token));
      } catch {
        shutdownUnavailable = true;
      }
    }
    await restoreDraft();
  }

  probeHelpInstalled();
  void initializeDraft();
</script>

<svelte:window onkeydown={onWindowKeydown} onfocusin={onWindowFocusIn} />

<dialog
  class="shutdown-dialog"
  bind:this={shutdownDialog}
  aria-labelledby="shutdown-title"
  aria-describedby={shutdownPhase === "failed" ? "shutdown-help" : undefined}
  oncancel={(event) => {
    event.preventDefault();
    respondToFailure(false);
  }}
>
  {#if shutdownPhase === "failed"}
    <h2 id="shutdown-title">Draft not saved</h2>
    <p id="shutdown-help">
      Your changes could not be saved. If you close now, you will lose them.
      Keep editing to copy your SQL or shorten it to 64 KiB. If you disconnected, reopen a database to see the editor.
    </p>
    <div class="confirm-actions">
      <button type="button" bind:this={keepEditing} onclick={() => respondToFailure(false)}>
        Keep editing
      </button>
      <button type="button" onclick={() => respondToFailure(true)}>Discard unsaved changes and close</button>
    </div>
  {:else}
    <p id="shutdown-title" role="status">{shutdownPhase === "saving" ? "Checking draft…" : "Please wait…"}</p>
  {/if}
</dialog>

<a class="skip-link" href="#main-content" onclick={focusMain}>
  Skip to main content
</a>

<header class="banner" data-region="banner">
  {#if session !== null}
    <h1 id="workspace-title">900DB SQLite workspace</h1>
  {/if}
  <MenuBar
    bind:this={menuBar}
    blocked={overlayOpen || queryPanel?.isReviewDialogOpen() === true}
    context={availabilityContext}
    onCommand={onCommand}
  />
</header>

{#if paletteOpen}
  <CommandPalette
    open={paletteOpen}
    context={availabilityContext}
    commands={paletteSurfaceCommands()}
    objects={cachedObjects}
    helpTopics={helpTopics}
    onCommand={onCommand}
    onSelectObject={onSelectObject}
    onSelectHelpTopic={onSelectHelpTopic}
    onClose={() => (paletteOpen = false)}
  />
{/if}

{#if settingsOpen}
  <SettingsDialog
    open={settingsOpen}
    historyVersion={historyVersion}
    onCommand={onCommand}
    onClose={() => (settingsOpen = false)}
  />
{/if}

{#if inspectorTarget !== null}
  <ValueInspector
    open={inspectorTarget !== null}
    value={inspectorTarget.value}
    column={inspectorTarget.column}
    rowIndex={inspectorTarget.rowIndex}
    restoreFocusTo={inspectorTarget.restoreFocusTo}
    onClose={() => (inspectorTarget = null)}
  />
{/if}

{#if discardConfirmOpen}
  <div class="confirm-backdrop" aria-hidden="true"></div>
  <div
    class="confirm-dialog"
    use:modalSurface
    role="dialog"
    aria-modal="true"
    aria-label="Discard query draft"
    tabindex="-1"
    bind:this={discardDialogEl}
    onkeydown={onDiscardConfirmKeydown}
  >
    <p class="confirm-question">Discard the current query draft?</p>
    <div class="confirm-actions">
      <button
        type="button"
        bind:this={discardCancelButton}
        onclick={cancelDiscardConfirm}
      >
        Cancel
      </button>
      <button type="button" onclick={performBlankQuery}>Discard</button>
    </div>
  </div>
{/if}

{#if session === null}
  <ConnectScreen busy={connecting} error={connectError} onOpen={reopenConnection} />
  <footer class="statusbar" data-region="footer">
    {#if statusMessage}
      <span class="status" role="status">{statusMessage}</span>
    {/if}
    <span class="muted">Renderer boundary v{RENDERER_BOUNDARY_VERSION}</span>
  </footer>
{:else}
  {#key session.session_id}
    <div class="workspace">
      <nav class="nav" tabindex="-1" aria-label="Database objects" data-region="navigation">
        <BrowseSidebar
          bind:this={sidebar}
          sessionId={session.session_id}
          sessionClosing={disconnecting}
          {isCurrentSession}
          onSelect={onSelect}
          onOpenObject={openBrowse}
          onObjectsChange={(objects) => (cachedObjects = objects)}
          onObjectContextMenu={onObjectContextMenu}
        />
      </nav>
      <main
        id="main-content"
        class="main"
        aria-labelledby="workspace-title"
        tabindex="-1"
        data-region="main"
      >
        <!-- Keep the status mounted when either tab panel is hidden. -->
        <span class="query-announcement" role="status" aria-live="polite" aria-atomic="true"
          >{queryAnnouncement}</span
        >
        <section class="panel">
          <header class="topbar">
            <div class="meta">
              <span class="engine">{session.engine}</span>
              <span class="readonly" title="Sessions are read-only by default">
                {session.read_only ? "read-only" : "read-write"}
              </span>
            </div>
            <button type="button" onclick={disconnect} disabled={connecting || disconnecting}>
              Disconnect
            </button>
          </header>

          <div class="content">
            {#if connectError}
              <p class="connect-error" role="alert">{connectError}</p>
            {/if}
            <div class="tablist" role="tablist" aria-label="Workspace">
              <button
                type="button"
                role="tab"
                id="query-tab"
                aria-selected={workspaceTab === "query"}
                tabindex={workspaceTab === "query" ? 0 : -1}
                onkeydown={onTabKeydown}
                onclick={revealQueryWorkspace}
              >
                Query
              </button>
              <button
                type="button"
                role="tab"
                id="browse-tab"
                aria-selected={workspaceTab === "browse"}
                tabindex={workspaceTab === "browse" ? 0 : -1}
                onkeydown={onTabKeydown}
                disabled={browseTarget === null}
                onclick={() => {
                  if (browseTarget !== null && queryPanel?.isReviewDialogOpen() !== true) {
                    switchTab("browse");
                  }
                }}
              >
                Browse
              </button>
            </div>
            {#if draftLoaded}
              <div class="workspace-pane" role="tabpanel" aria-labelledby="query-tab" hidden={workspaceTab !== "query"}>
                <QueryPanel
                  bind:this={queryPanel}
                  sessionId={session.session_id}
                  engine={session.engine}
                  sessionReadOnly={session.read_only}
                  sessionClosing={disconnecting}
                  {isCurrentSession}
                  initialDraft={draft}
                  {draftRestored}
                  {shutdownUnavailable}
                  onRequestChangeSession={() => void changeMode(true)}
                  onReviewOpen={prepareReview}
                  selectedObject={selected}
                  commandContext={availabilityContext}
                  onRun={runCurrentQuery}
                  onCancel={cancelCurrentOperation}
                  {onDraftChange}
                  {onDraftUsed}
                  onOperationStatus={announceQueryStatus}
                  onStatementExecuted={onStatementExecuted}
                  onResultChange={(hasResult) => (queryResultPresent = hasResult)}
                  onCellFocusChange={(active) => (queryCellActive = active)}
                  onCellContextMenu={onGridContextMenu}
                />
              </div>
            {/if}
            {#if browseTarget !== null}
              <div class="workspace-pane" role="tabpanel" aria-labelledby="browse-tab" hidden={workspaceTab !== "browse"}>
                <BrowsePanel
                  bind:this={browsePanel}
                  sessionId={session.session_id}
                  sessionClosing={disconnecting}
                  {isCurrentSession}
                  object={browseTarget}
                  commandContext={availabilityContext}
                  onCancelBeforeRead={() => showStatus("Browse cancelled before reading rows.")}
                  {onStatementExecuted}
                  onCellFocusChange={(active) => (browseCellActive = active)}
                  onCellContextMenu={onGridContextMenu}
                />
              </div>
            {/if}
          </div>

          <ActivityPanel
            open={activityOpen}
            connected={session !== null}
            historyVersion={historyVersion}
            onCommand={onCommand}
          />
        </section>
        {#if contextMenu !== null}
          <ContextMenu
            items={contextMenuItems}
            label={contextMenu.label}
            anchor={contextMenu.anchor}
            position={contextMenu.position}
            onCommand={onContextMenuCommand}
            onClose={() => (contextMenu = null)}
          />
        {/if}
      </main>
    </div>
  {/key}
  <footer class="statusbar" data-region="footer">
    <span class="engine">{session.engine}</span>
    <button
      type="button"
      class="badge mode-toggle"
      aria-pressed={session.read_only ? "false" : "true"}
      title="Sessions are read-only by default; click to review a change of mode"
      onclick={onModeToggle}
      disabled={disconnecting || changingMode}
    >
      {session.read_only ? "read-only" : "read-write"}
    </button>
    <button
      type="button"
      class="badge activity-toggle"
      aria-pressed={activityOpen ? "true" : "false"}
      title="Show or hide the activity panel"
      onclick={() => (activityOpen = !activityOpen)}
    >
      Activity
    </button>
    <span class="cancel-status" aria-live="polite" role={cancellingBrowse ? "status" : undefined}
      >{cancellingBrowse ? "Browse cancellation requested." : ""}</span
    >
    <span class="cancel-status" aria-live="polite" role={queryCancellationStatus ? "status" : undefined}
      >{queryCancellationStatus}</span
    >
    {#if !cancellingBrowse && blockedByPage !== null && browsePanel?.pageRequestId() === blockedByPage}
      <span class="status" role="status">Wait for the current page or cancel it before opening another object.</span>
    {/if}
    {#if statusMessage}
      <span class="status" role="status">{statusMessage}</span>
    {/if}
    <span class="muted">Renderer boundary v{RENDERER_BOUNDARY_VERSION}</span>
  </footer>
{/if}

<style>
  :global(body, #app) {
    margin: 0;
    height: 100vh;
  }
  :global(#app) {
    display: flex;
    flex-direction: column;
  }
  #workspace-title, .query-announcement {
    position: absolute;
    width: 1px;
    height: 1px;
    margin: 0;
    overflow: hidden;
    clip-path: inset(50%);
    white-space: nowrap;
  }
  .skip-link {
    position: absolute;
    left: -9999px;
    top: 0;
    z-index: 1000;
    padding: 0.5rem 1rem;
    background: #1d4ed8;
    color: #e2e8f0;
    border-radius: 0 0 0.35rem 0;
    font-family: system-ui, sans-serif;
    text-decoration: none;
  }
  .skip-link:focus {
    left: 0;
    outline: 2px solid #60a5fa;
  }
  .banner {
    position: relative;
    z-index: 20;
  }
  .workspace {
    display: flex;
    --workspace-padding: min(1.5rem, 3vh);
    flex: 1 0 16rem;
    min-height: 0;
    color: #e2e8f0;
    font-family: system-ui, sans-serif;
    overflow: hidden;
    min-width: 0;
  }
  .nav {
    display: flex;
    flex: 0 0 auto;
    min-width: 0;
    overflow: hidden;
  }
  .main {
    flex: 1 1 auto;
    min-width: 0;
  }
  .main:focus-visible {
    outline: 2px solid #60a5fa;
    outline-offset: -2px;
  }
  .panel {
    display: flex;
    flex-direction: column;
    min-width: 0;
    height: 100%;
  }
  .topbar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 0.6rem 1rem;
    border-bottom: 1px solid #1f2937;
    background: #0f172a;
  }
  .meta {
    display: flex;
    gap: 0.75rem;
    align-items: baseline;
  }
  .engine {
    font-weight: 600;
    text-transform: capitalize;
  }
  .readonly {
    font-size: 0.75rem;
    color: #94a3b8;
  }
  .topbar button {
    font: inherit;
    padding: 0.35rem 0.75rem;
    border: 1px solid #334155;
    border-radius: 0.4rem;
    background: #1e293b;
    color: #e2e8f0;
    cursor: pointer;
  }
  .tablist {
    display: flex;
    gap: 0.25rem;
    margin-bottom: 0.75rem;
  }
  .tablist button {
    font: inherit;
    padding: 0.3rem 0.8rem;
    border: 1px solid #334155;
    border-radius: 0.35rem;
    background: #1e293b;
    color: #e2e8f0;
    cursor: pointer;
  }
  .tablist button[aria-selected="true"] {
    background: #1d4ed8;
    border-color: #1d4ed8;
  }
  .tablist button:disabled {
    opacity: 0.5;
    cursor: default;
  }
  .content {
    padding: var(--workspace-padding);
    overflow: hidden;
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }
  .workspace-pane {
    flex: 1 1 auto;
    min-height: 0;
    display: flex;
    flex-direction: column;
    overflow: auto;
  }
  .workspace-pane[hidden] {
    display: none;
  }
  .statusbar {
    position: relative;
    z-index: 20;
    display: flex;
    gap: 0.75rem;
    align-items: center;
    flex: none;
    flex-wrap: wrap;
    padding: 0 1rem;
    border-top: 1px solid #1f2937;
    background: #0f172a;
    color: #e2e8f0;
    font-family: system-ui, sans-serif;
    font-size: 0.75rem;
    min-height: 2rem;
    box-sizing: border-box;
  }
  @media (max-width: 44rem) {
    .workspace {
      --workspace-padding: 0.4rem;
    }
    .statusbar {
      padding: 0 0.4rem;
    }
    .topbar {
      padding: 0.4rem;
    }
    .meta, .statusbar {
      gap: 0.35rem;
    }
    .topbar, .meta {
      flex-wrap: wrap;
    }
    .statusbar .muted {
      display: none;
    }
  }
  /* Stack the navigator when even the two tab labels no longer fit beside it. */
  @media (max-width: 19rem) {
    .workspace {
      flex-direction: column;
      flex-basis: 24rem;
    }
    .nav {
      flex-basis: 6rem;
    }
    .main {
      min-height: 0;
    }
  }
  .statusbar .badge {
    min-height: 24px;
    color: #94a3b8;
  }
  .statusbar .mode-toggle {
    font: inherit;
    padding: 0.05rem 0.45rem;
    border: 1px solid #334155;
    border-radius: 0.4rem;
    background: #1e293b;
    color: #94a3b8;
    cursor: pointer;
  }
  .statusbar .mode-toggle:hover {
    background: #273449;
    color: #cbd5e1;
  }
  .statusbar .activity-toggle {
    font: inherit;
    padding: 0.05rem 0.45rem;
    border: 1px solid #334155;
    border-radius: 0.4rem;
    background: #1e293b;
    color: #94a3b8;
    cursor: pointer;
  }
  .statusbar .activity-toggle[aria-pressed="true"] {
    background: #273449;
    color: #cbd5e1;
  }
  .statusbar .activity-toggle:hover {
    background: #273449;
    color: #cbd5e1;
  }
  .statusbar .activity-toggle:focus-visible,
  .statusbar .mode-toggle:focus-visible {
    outline: 2px solid #60a5fa;
    outline-offset: 1px;
  }
  /* Leave the live regions mounted without adding gaps to the idle bar. */
  .cancel-status:empty {
    position: absolute;
  }
  .statusbar .status {
    color: #cbd5e1;
  }
  .statusbar .muted {
    color: #a5b4c8;
    margin-left: auto;
  }
  .connect-error {
    color: #fca5a5;
    margin: 0 0 0.75rem;
  }

  /* Draft-discard confirm (SPRINT-029): the same modal pattern as the
   * review dialog — fixed overlay, dialog above the banner, focus trapped
   * between Cancel and Discard, Escape always cancels. */
  .confirm-backdrop {
    position: fixed;
    inset: 0;
    z-index: 25;
    background: rgba(0, 0, 0, 0.5);
  }
  .shutdown-dialog {
    width: min(28rem, calc(100vw - 2rem));
    max-height: calc(100vh - 2rem);
    box-sizing: border-box;
    background: #0f172a;
    color: #e2e8f0;
    border: 1px solid #334155;
    border-radius: 0.5rem;
    font: 1rem system-ui, sans-serif;
    overflow-wrap: anywhere;
  }
  .shutdown-dialog::backdrop {
    background: rgba(0, 0, 0, 0.6);
  }
  .shutdown-dialog h2 {
    margin: 0;
    font-size: 1.15rem;
  }
  .shutdown-dialog .confirm-actions {
    flex-wrap: wrap;
  }
  .confirm-dialog {
    position: fixed;
    top: clamp(3.5rem, 20vh, 24vh);
    left: 50%;
    transform: translateX(-50%);
    z-index: 30;
    width: min(28rem, calc(100vw - 3rem));
    box-sizing: border-box;
    display: flex;
    flex-direction: column;
    gap: 0.75rem;
    padding: 1rem 1.1rem;
    background: #0f172a;
    border: 1px solid #334155;
    border-radius: 0.5rem;
    box-shadow: 0 12px 32px rgba(0, 0, 0, 0.5);
    font-family: system-ui, sans-serif;
    color: #e2e8f0;
  }
  .confirm-dialog:focus-visible {
    outline: 2px solid #60a5fa;
    outline-offset: -2px;
  }
  .confirm-question {
    margin: 0;
    font-size: 0.95rem;
  }
  .confirm-actions {
    display: flex;
    justify-content: flex-end;
    gap: 0.5rem;
  }
  .confirm-actions button {
    font: inherit;
    padding: 0.35rem 0.85rem;
    border: 1px solid #334155;
    border-radius: 0.4rem;
    background: #1e293b;
    color: #e2e8f0;
    cursor: pointer;
  }
  .confirm-actions button:hover {
    background: #273449;
  }
  .confirm-actions button:focus-visible {
    outline: 2px solid #60a5fa;
    outline-offset: 1px;
  }

  @media (forced-colors: active) {
    .confirm-dialog, .shutdown-dialog {
      border: 1px solid CanvasText;
    }
    .confirm-actions button {
      border: 1px solid ButtonBorder;
    }
  }

  /* Forced-colors / High-contrast: keep selected/hover/focus state indicators
     visible when the platform strips background colors. The shell delivers
     borders for the selected treeitem, focused gridcell, and menu hover/active
     so the background-only indicators used under normal colors remain
     perceivable. */
  @media (forced-colors: active) {
    .skip-link:focus {
      border: 1px solid ButtonText;
    }
    .tablist button[aria-selected="true"],
    .statusbar .badge[aria-pressed="true"] {
      text-decoration: underline;
    }
    .topbar button,
    .statusbar .mode-toggle,
    .statusbar .activity-toggle {
      border: 1px solid ButtonBorder;
    }
    .statusbar {
      border-top: 1px solid CanvasText;
    }
    :global(.row.selected) {
      border: 1px solid Highlight;
    }
    :global([role="gridcell"]:focus),
    :global([role="columnheader"]:focus) {
      outline: 2px solid ButtonText;
      outline-offset: -2px;
    }
    .main:focus-visible {
      outline: 2px solid ButtonText;
      outline-offset: -2px;
    }
    :global([role="menubar"] button:hover),
    :global([role="menubar"] button[aria-expanded="true"]),
    :global([role="menu"] li:hover),
    :global([role="menu"] li:focus-visible) {
      border: 1px solid ButtonText;
    }
  }

  /* Reduced-motion: the shell has no transitions today; this guard ensures
     any future animation is honored. */
  @media (prefers-reduced-motion: reduce) {
    :global(*) {
      transition: none !important;
      animation: none !important;
      scroll-behavior: auto !important;
    }
  }
</style>
