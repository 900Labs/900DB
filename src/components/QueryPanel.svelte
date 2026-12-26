<script lang="ts">
  import { availability, type AvailabilityContext } from "../lib/menu-model";
  import { modalSurface, cycleDialog } from "../lib/modal";
  import { onDestroy } from "svelte";
  import type { ObjectInfo, StatementReview } from "../lib/ipc";
  import {
    startQuery,
    nextBatch,
    cancelOperation,
    exportQuery,
    reviewStatement,
    executeMutation,
    saveDraft,
  } from "../lib/ipc";
  import type { DbValue } from "../lib/dbvalue";
  import type { FocusedCell } from "../lib/results-grid";
  import { allocateRequestId } from "../lib/operation-request";
  import { prefillSql, columnNames, pullPreview } from "../lib/query";
  import ResultsGrid from "./ResultsGrid.svelte";

  let {
    sessionId,
    engine,
    sessionReadOnly,
    sessionClosing,
    isCurrentSession,
    initialDraft = null,
    onRequestChangeSession,
    onReviewOpen,
    selectedObject,
    commandContext,
    onRun,
    onCancel,
    onDraftChange,
    onDraftUsed,
    onOperationStatus,
    onStatementExecuted,
    onResultChange,
    onCellFocusChange,
    onCellContextMenu,
    draftRestored = false,
  }: {
    sessionId: string;
    engine: string;
    sessionReadOnly: boolean;
    sessionClosing: boolean;
    isCurrentSession: (id: string) => boolean;
    initialDraft?: string | null;
    draftRestored?: boolean;
    onRequestChangeSession?: () => void;
    onReviewOpen?: () => boolean | void;
    selectedObject: ObjectInfo | null;
    commandContext: AvailabilityContext;
    onRun: () => void;
    onCancel: () => void;
    onDraftChange?: (text: string) => void;
    onDraftUsed?: () => void;
    onOperationStatus?: (sessionId: string, text: string) => void;
    onStatementExecuted?: () => void;
    onResultChange?: (hasResult: boolean) => void;
    onCellFocusChange?: (active: boolean) => void;
    onCellContextMenu?: (
      anchor: HTMLElement | null,
      position: { x: number; y: number } | null,
    ) => void;
  } = $props();

  // The restored draft seeds the editor as PLAIN TEXT — visibly unexecuted
  // (CMD-010): no run, no history entry, empty results. Nothing about the
  // restore path invokes the engine. The seed deliberately captures the
  // prop's value ONCE at mount.
  // svelte-ignore state_referenced_locally
  let sql = $state(initialDraft ?? "");
  let lastPrefill = $state("");
  let rows = $state<DbValue[][]>([]);
  let resultColumns = $state<string[]>([]);
  // Export and write errors must not change the outcome of an earlier preview.
  let previewState = $state<"none" | "complete" | "limited" | "incomplete">("none");
  let loading = $state(false);
  // Identity spans classification and every batch of this particular Run.
  // Clearing a read must never release the busy state of a write or export.
  // The panel is keyed by session. Carry this ID across the IPC boundary
  // so a delayed Cancel cannot terminate a replacement read.
  let previewSequence = 0;
  let previewRequest = $state.raw<{ id: number; reviewing: boolean } | null>(null);
  let operationRequest: { id: number; kind: "export" | "write" } | null = null;
  let cancelRequest = $state<symbol | null>(null);

  function setLoading(active: boolean): void {
    // A delayed Cancel error belongs only to the operation it targeted.
    cancelRequest = null;
    if (!active) operationRequest = null;
    loading = active;
  }
  let error = $state<string | null>(null);
  let exportFormat = $state("Csv");
  let exportMsg = $state<string | null>(null);
  let mutationMsg = $state<string | null>(null);

  function clearOperationStatus(): void {
    exportMsg = null;
    onOperationStatus?.(sessionId, "");
  }

  // SPRINT-023c review-first flow: Run ALWAYS asks the native classifier
  // first (`reviewStatement` — local, bounded, nothing executes). Read-class
  // input runs exactly as before; a single-statement data-write/schema-change
  // opens the review dialog below; admin/unknown/multi-statement input is
  // refused with NOTHING invoked. The renderer displays native review output
  // only — it never adds classification rules of its own.
  interface ReviewDialogState {
    sessionId: string;
    sql: string;
    review: StatementReview;
    typedWord: string;
  }
  let reviewDialog = $state<ReviewDialogState | null>(null);
  let reviewDialogEl = $state<HTMLElement | null>(null);
  let editorEl = $state<HTMLTextAreaElement | null>(null);
  let reviewSavedFocus: HTMLElement | null = null;
  let destroyed = false;

  let headers = $derived(columnNames(resultColumns, rows));
  let resultVersion = $state(0);
  let resultsGrid: ResultsGrid | null = $state(null);

  // Pre-fill the editor when an object is selected. The text is user-editable
  // and never executed automatically. The selection prop is read FIRST on
  // every run so the effect stays tracked even when a guard branch returns
  // early — a run that read no reactive state would de-track this effect
  // permanently and kill select-to-prefill for the editor's lifetime.
  // `suppressPrefillForName` is scoped to the object that was selected when
  // the editor was blanked: it suppresses exactly that one still-live
  // selection and is consumed OR cleared on every run, so it can never
  // linger and swallow a later, different selection (an explicit prefill
  // request). Null when no selection was live at blanking time.
  let suppressPrefillForName: string | null = null;
  $effect(() => {
    const selection = selectedObject;
    if (suppressPrefillForName !== null) {
      const guard = suppressPrefillForName;
      suppressPrefillForName = null;
      if (selection !== null && selection.name === guard) {
        // The editor was just blanked by New Query / Close Tab while THIS
        // object's selection was live: the blank survives that one run.
        return;
      }
      // A different (or no) selection: the guard is stale — prefill normally.
    }
    if (selection === null) return;
    const next = prefillSql(selection.name);
    // Replace only an empty editor or the previous auto-prefill. A restored
    // or user-typed draft is left untouched (and is not persisted-over).
    if (sql === "" || sql === lastPrefill) {
      sql = next;
      lastPrefill = next;
    }
  });

  // Draft persistence (SPRINT-026b): every editor change mirrors to the App
  // (renderer-local, so a remount after disconnect/reconnect seeds exactly
  // what was typed) and schedules a DEBOUNCED native save. Saving is
  // best-effort and silent except for one honest case: a natively refused
  // oversized draft (64 KiB ceiling) shows the transient "Draft not saved:
  // too large." notice — never a silent truncation. A store that is
  // unavailable or fails I/O skips silently (the draft stays in memory).
  const DRAFT_SAVE_DELAY_MS = 500;
  const DRAFT_NOTICE_MS = 4000;
  let draftNotice = $state<string | null>(null);
  let draftNoticeTimer: ReturnType<typeof setTimeout> | null = null;
  let draftSaveTimer: ReturnType<typeof setTimeout> | null = null;
  let firstDraftEffectRun = true;

  onDestroy(() => {
    destroyed = true;
    if (draftNoticeTimer !== null) clearTimeout(draftNoticeTimer);
  });

  function isCurrent(id: string): boolean {
    return !destroyed && isCurrentSession(id);
  }

  function showDraftNotice(message: string): void {
    draftNotice = message;
    if (draftNoticeTimer !== null) clearTimeout(draftNoticeTimer);
    draftNoticeTimer = setTimeout(() => {
      draftNotice = null;
      draftNoticeTimer = null;
    }, DRAFT_NOTICE_MS);
  }

  async function persistDraft(text: string): Promise<void> {
    try {
      await saveDraft(text);
    } catch (e) {
      if (!destroyed && toMessage(e).includes("draft text exceeds")) {
        showDraftNotice("Draft not saved: too large.");
      }
    }
  }

  // SPRINT-029: New Query / Close Tab persist the empty draft IMMEDIATELY
  // (not debounce-dependent) so no stale-restore window exists. The next
  // debounced run for that same change is skipped to avoid a duplicate save.
  let skipNextDraftDebounce = false;
  $effect(() => {
    const text = sql;
    onDraftChange?.(text);
    if (firstDraftEffectRun) {
      // The mount run carries the restored/empty text — nothing to save.
      firstDraftEffectRun = false;
      return;
    }
    if (skipNextDraftDebounce) {
      skipNextDraftDebounce = false;
      return;
    }
    if (draftSaveTimer !== null) clearTimeout(draftSaveTimer);
    draftSaveTimer = setTimeout(() => {
      draftSaveTimer = null;
      void persistDraft(text);
    }, DRAFT_SAVE_DELAY_MS);
    return () => {
      if (draftSaveTimer !== null) {
        clearTimeout(draftSaveTimer);
        draftSaveTimer = null;
      }
    };
  });

  // Surface result presence (completed or stale) so the shared availability
  // evaluator can gate `query.clear_result` honestly.
  $effect(() => {
    onResultChange?.(rows.length > 0 || resultColumns.length > 0);
  });

  let canRun = $derived(availability("query.run_current", commandContext).enabled);
  let canCancel = $derived(availability("query.cancel", commandContext).enabled);
  let canExport = $derived(availability("data.export_scope", commandContext).enabled);

  export function operationActive(): boolean {
    return loading;
  }

  export function cancellationStatus(): string {
    if (cancelRequest === null || operationRequest === null) return "";
    return operationRequest.kind === "write"
      ? "Write cancellation requested."
      : "Export cancellation requested.";
  }

  function toMessage(e: unknown): string {
    if (typeof e === "string") return e;
    if (e instanceof Error) return e.message;
    return String(e);
  }

  // Class label for the review dialog, derived from the native review only.
  function classLabel(review: StatementReview): string {
    if (review.class === "data_write") return "data write";
    if (review.class === "schema_change") return "schema change";
    return review.class;
  }

  // Honest refusal text for admin/unknown/multi-statement input, derived
  // from the native review data. Nothing was executed in these cases.
  function refusalMessage(review: StatementReview): string {
    if (review.multi_statement) {
      return "Not executed: exactly one statement per run.";
    }
    if (review.class === "admin") {
      return "Not supported in this build: connection-level statements are never executed.";
    }
    return "Unrecognized statement — nothing was executed.";
  }

  // Mirrors (never replaces) the native typed-verb rule: trimmed,
  // case-insensitive equality with the classifier's primary verb. Native
  // still verifies the word; this only keeps the button honest.
  function typedWordMatches(): boolean {
    const dialog = reviewDialog;
    if (dialog === null) return false;
    if (!dialog.review.destructive) return true;
    const verb = dialog.review.primary_verb;
    if (typeof verb !== "string") return false;
    return dialog.typedWord.trim().toLowerCase() === verb.toLowerCase();
  }

  function openReviewDialog(sid: string, sqlText: string, review: StatementReview): void {
    if (onReviewOpen?.() === false) {
      error = "Nothing executed. Close the open menu or dialog and run again to review.";
      return;
    }
    reviewSavedFocus =
      document.activeElement instanceof HTMLElement ? document.activeElement : null;
    reviewDialog = { sessionId: sid, sql: sqlText, review, typedWord: "" };
    queueMicrotask(() => {
      if (isCurrent(sid)) reviewDialogEl?.focus();
    });
  }

  function closeReviewDialog(): void {
    const sid = reviewDialog?.sessionId;
    reviewDialog = null;
    const el = reviewSavedFocus;
    reviewSavedFocus = null;
    queueMicrotask(() => {
      if (sid === undefined || !isCurrent(sid)) return;
      if (
        el?.isConnected &&
        el !== document.body &&
        el.closest("[hidden], [inert]") === null &&
        !el.matches(":disabled")
      ) {
        el.focus();
        if (document.activeElement === el) return;
      }
      editorEl?.focus();
    });
  }

  // Cancel/Escape leaves the draft untouched and sends no native command.
  function cancelMutation(): void {
    if (reviewDialog === null) return;
    closeReviewDialog();
  }

  function requestWriteMode(): void {
    if (reviewDialog !== null && isCurrent(reviewDialog.sessionId) && !sessionClosing) {
      onRequestChangeSession?.();
    }
  }

  async function confirmMutation(): Promise<void> {
    const dialog = reviewDialog;
    if (dialog === null || !isCurrent(dialog.sessionId) || sessionClosing || !typedWordMatches()) {
      return;
    }
    const reviewId = dialog.review.review_id;
    if (!reviewId) {
      closeReviewDialog();
      error = "Review unavailable. Run the statement again to review it.";
      return;
    }
    // The dialog's own captured string is BOTH the statement shown above and
    // the confirmedSql echo — byte-exact by construction, never reformatted.
    // The NATIVE dialog from SPRINT-024 H4 still pops as the unspoofable
    // second confirmation.
    const typed = dialog.review.destructive ? dialog.typedWord.trim() : null;
    closeReviewDialog();
    setLoading(true);
    error = null;
    clearOperationStatus();
    mutationMsg = null;
    try {
      operationRequest = { id: allocateRequestId(), kind: "write" };
      const outcome = await executeMutation(
        dialog.sessionId, dialog.sql, dialog.sql, typed, reviewId, operationRequest.id,
      );
      if (!isCurrent(dialog.sessionId)) return;
      // A committed write supersedes any error from a failed Cancel request.
      error = null;
      // rows_affected rendered honestly: the engine's changed-row count for
      // data writes; schema changes report 0 by native determinism, so the
      // schema message does not quote the count.
      mutationMsg =
        dialog.review.class === "schema_change"
          ? "Schema change applied."
          : `Statement applied — rows affected: ${outcome.rows_affected}.`;
    } catch (e) {
      if (isCurrent(dialog.sessionId)) error = toMessage(e);
    } finally {
      if (isCurrent(dialog.sessionId)) {
        setLoading(false);
        // The native layer records executed statements. Refresh Activity
        // when the operation settles for the current workspace.
        onStatementExecuted?.();
      }
    }
  }

  // The dialog owns the keyboard while open: Escape always cancels (never
  // confirms), Tab cycles inside the dialog (focus trap), and every key is
  // stopped from reaching the App-level accelerators underneath.
  function onReviewDialogKeydown(event: KeyboardEvent): void {
    event.stopPropagation();
    if (event.key === "Escape") {
      event.preventDefault();
      cancelMutation();
      return;
    }
    cycleDialog(event, reviewDialogEl);
  }

  // A local clear/blank stops future pulls without sending a cancel command
  // that could interrupt a different operation on the same connection.
  export function invalidatePreview(): void {
    if (previewRequest === null) return;
    previewRequest = null;
    setLoading(false);
  }

  async function runQuery() {
    const sid = sessionId;
    if (!isCurrent(sid) || sessionClosing || loading || reviewDialog !== null) return;
    const request = { id: ++previewSequence, reviewing: true };
    previewRequest = request;
    const current = () => previewRequest === request && isCurrent(sid) && !sessionClosing;
    const text = sql;
    onDraftUsed?.();
    error = null;
    clearOperationStatus();
    mutationMsg = null;
    setLoading(true);
    let startedRead = false;
    let receivedBatch = false;
    try {
      const review = await reviewStatement(sid, text, request.id);
      if (!current()) return;
      request.reviewing = false;
      if (review.class === "read_only") {
        startedRead = true;
        const preview = await pullPreview(
          () => startQuery(sid, text, request.id),
          (token) => nextBatch(sid, token),
          (partial) => {
            if (!receivedBatch) resultVersion++;
            receivedBatch = true;
            rows = partial.rows;
            resultColumns = partial.columns;
            previewState = partial.truncated ? "limited" : "complete";
          },
          current,
        );
        // Limited previews already have their own status. Announce a full
        // result only after the current read has finished receiving batches.
        if (current() && !preview.truncated) {
          const count = preview.rows.length;
          onOperationStatus?.(
            sid,
            `Query complete. ${count} ${count === 1 ? "row" : "rows"} returned.`,
          );
        }
      } else if (
        (review.class === "data_write" || review.class === "schema_change") &&
        !review.multi_statement
      ) {
        openReviewDialog(sid, text, review);
      } else {
        error = refusalMessage(review);
        rows = [];
        resultColumns = [];
        previewState = "none";
      }
    } catch (e) {
      if (!current()) return;
      error = toMessage(e);
      // A late failure must not discard rows from this run or leave an
      // earlier run's columns attached to a failed first batch.
      if (receivedBatch) {
        previewState = "incomplete";
      } else {
        rows = [];
        resultColumns = [];
        previewState = "none";
      }
    } finally {
      if (current()) {
        previewRequest = null;
        setLoading(false);
      }
      // A late native outcome can reach Activity after Clear result. It
      // must never restore the cleared grid or change a newer request.
      if (startedRead && isCurrent(sid) && !sessionClosing) onStatementExecuted?.();
    }
  }

  async function cancelQuery() {
    const sid = sessionId;
    if (!isCurrent(sid) || !canCancel || !loading) return;
    if (previewRequest?.reviewing) {
      // Classification does not own a native operation. Ignore its reply
      // without targeting any other work on this session.
      invalidatePreview();
      onOperationStatus?.(sid, "Query cancelled before execution.");
      return;
    }
    const target = previewRequest !== null
      ? { previewId: previewRequest.id }
      : operationRequest !== null ? { requestId: operationRequest.id } : null;
    if (target === null) return;
    if (operationRequest !== null) error = null;
    const request = Symbol();
    cancelRequest = request;
    try {
      await cancelOperation(sid, target);
      // Cancelling between pulls can record the terminal outcome even when
      // the renderer no longer owns the preview. A write refreshes Activity
      // when it settles, never on a Cancel acknowledgement.
      if ("previewId" in target && isCurrent(sid) && !sessionClosing) onStatementExecuted?.();
    } catch (e) {
      if (cancelRequest === request && isCurrent(sid) && !sessionClosing) {
        cancelRequest = null;
        error = toMessage(e);
      }
    }
  }

  async function doExport() {
    const sid = sessionId;
    if (!isCurrent(sid) || !canExport || reviewDialog !== null) return;
    error = null;
    clearOperationStatus();
    setLoading(true);
    try {
      // The native side opens the OS save dialog itself and natively
      // classifies the SQL first; a user cancel is the distinct
      // "cancelled" outcome, never an error (SPRINT-024 H2/M5).
      operationRequest = { id: allocateRequestId(), kind: "export" };
      const outcome = await exportQuery(sid, sql, exportFormat, operationRequest.id);
      if (!isCurrent(sid)) return;
      // Publication can succeed even when a Cancel request failed.
      error = null;
      if (outcome.status === "cancelled") {
        exportMsg = "Export cancelled.";
      } else {
        onDraftUsed?.();
        const { rows_written: count, bytes_written: bytes } = outcome.summary;
        const hasCounts =
          Number.isSafeInteger(count) && count >= 0 && Number.isSafeInteger(bytes) && bytes >= 0;
        exportMsg = hasCounts
          ? `Exported ${count} ${count === 1 ? "row" : "rows"} (${bytes} ${bytes === 1 ? "byte" : "bytes"}).`
          : "Export completed.";
      }
      onOperationStatus?.(sid, exportMsg);
    } catch (e) {
      if (isCurrent(sid)) error = toMessage(e);
    } finally {
      if (isCurrent(sid)) setLoading(false);
    }
  }

  export function openContextMenuForFocused(): boolean {
    return resultsGrid?.openContextMenuForFocused() ?? false;
  }

  export function focusedCellValue(): DbValue | null {
    return resultsGrid?.focusedCellValue() ?? null;
  }

  export function focusedCellTarget(): FocusedCell | null {
    return resultsGrid?.focusedCellTarget() ?? null;
  }

  // SPRINT-029 `query.clear_result`: clears the result grid and the result
  // area's status ONLY. The editor text and the persisted draft are
  // untouched, and nothing is invoked — zero IPC by construction.
  export function clearResult(): void {
    invalidatePreview();
    rows = [];
    resultColumns = [];
    previewState = "none";
    error = null;
    clearOperationStatus();
    mutationMsg = null;
  }

  // SPRINT-029 `query.new` / `file.close_tab` (single-tab semantics): blank
  // the editor, clear the result, and keep the blank stable against the
  // object selection that is live right now (a later, different selection
  // is an explicit prefill request and always prefills). The IMMEDIATE
  // saveDraft("") is issued by the App dispatch (one code path for the
  // connected and disconnected workspaces); the debounced mirror of this
  // change is skipped so exactly one save happens. NEVER executes anything.
  // The prefill guard is armed ONLY when a selection is live and the editor
  // held text, and the draft effect reads `sql` first on every run, so both
  // guards are genuinely once — no path lingers either across an unrelated
  // selection or into a later edit's save.
  export function blankForNewQuery(): void {
    if (draftSaveTimer !== null) {
      clearTimeout(draftSaveTimer);
      draftSaveTimer = null;
    }
    if (selectedObject !== null && (sql !== "" || lastPrefill !== "")) {
      suppressPrefillForName = selectedObject.name;
    }
    if (sql !== "") skipNextDraftDebounce = true;
    sql = "";
    lastPrefill = "";
    clearResult();
  }

  export function flushPendingDraft(): void {
    onDraftChange?.(sql);
    if (draftSaveTimer === null) return;
    clearTimeout(draftSaveTimer);
    draftSaveTimer = null;
    void persistDraft(sql);
  }

  export function focusEditor(): void {
    editorEl?.focus();
  }

  export async function run(): Promise<void> {
    await runQuery();
  }
  export async function cancel(): Promise<void> {
    await cancelQuery();
  }
  export async function exportScope(): Promise<void> {
    await doExport();
  }
  export function isReviewDialogOpen(): boolean {
    return reviewDialog !== null;
  }
</script>

<section class="query-panel">
  {#if selectedObject}
    <h2>{selectedObject.kind}: {selectedObject.name}</h2>
  {/if}

  <div class="editor">
    <textarea
      class="sql"
      aria-label="SQL editor"
      bind:this={editorEl}
      bind:value={sql}
      placeholder="SELECT * FROM …"
      spellcheck="false"
      rows="6"
    ></textarea>
    <div class="actions">
      <button type="button" class="primary" onclick={onRun} disabled={!canRun}>
        {loading ? "Running…" : "Run"}
      </button>
      <button type="button" onclick={onCancel} disabled={!canCancel}>
        Cancel
      </button>
      <div class="export-group">
        <label class="sr-only" for="export-format">Export format</label>
        <select id="export-format" bind:value={exportFormat}>
          <option value="Csv">CSV</option>
          <option value="Ndjson">NDJSON</option>
        </select>
        <button type="button" onclick={doExport} disabled={!canExport}>
          Export query SQL
        </button>
      </div>
    </div>
  </div>

  {#if error}
    <p class="error" role="alert">{error}</p>
  {/if}
  {#if draftNotice}
    <p class="draft-notice" role="status">{draftNotice}</p>
  {/if}
  {#if exportMsg}
    <p class="export-msg">{exportMsg}</p>
  {/if}
  {#if mutationMsg}
    <p class="export-msg" role="status">{mutationMsg}</p>
  {/if}

  {#if reviewDialog !== null}
    <div class="review-backdrop" aria-hidden="true"></div>
    <div
      class="review-dialog"
      use:modalSurface
      role="dialog"
      aria-modal="true"
      aria-label="Review native statement"
      tabindex="-1"
      bind:this={reviewDialogEl}
      onkeydown={onReviewDialogKeydown}
    >
      <h3>Review native statement</h3>
      <p class="review-meta">
        <span class="engine-badge">{engine}</span>
        <span class="class-badge">{classLabel(reviewDialog.review)}</span>
      </p>
      <!-- The EXACT statement text, byte-for-byte as it will be sent: never
           trimmed, reformatted, or silently truncated (scrollable instead).
           A read-only textarea keeps it keyboard-scrollable and selectable. -->
      <textarea
        class="statement"
        readonly
        wrap="off"
        rows="6"
        aria-label="Exact native statement"
        onkeydown={onReviewDialogKeydown}
        value={reviewDialog.sql}
      ></textarea>
      {#if reviewDialog.review.destructive}
        <p class="destructive-warning" role="alert">
          Destructive: this statement is classified destructive. Check the exact statement above; it may change or remove every matching row.
        </p>
        <label class="typed-label" for="typed-verb"
          >Type {reviewDialog.review.primary_verb} to confirm</label
        >
        <input
          id="typed-verb"
          class="typed-input"
          type="text"
          autocomplete="off"
          spellcheck="false"
          bind:value={reviewDialog.typedWord}
        />
      {/if}
      <p class="review-note">
        This statement runs in autocommit mode; this build has no transaction UI, and the number of affected rows is not known in advance.
      </p>
      <p class="review-note">You will confirm once more in a native dialog.</p>
      {#if sessionReadOnly}
        <p class="review-note">The session is read-only right now.</p>
        <button type="button" class="elevate" onclick={requestWriteMode} disabled={sessionClosing}>
          Enable write mode…
        </button>
      {/if}
      <div class="review-actions">
        <button type="button" onclick={cancelMutation}>Cancel</button>
        <button
          type="button"
          class="primary"
          onclick={confirmMutation}
          disabled={sessionClosing || !typedWordMatches()}
        >
          Confirm
        </button>
      </div>
    </div>
  {/if}

  <div class="results">
    {#if previewRequest && rows.length === 0}
      <p class="muted">Running query…</p>
    {:else if previewState === "none"}
      <p class="muted">No results yet. Run the editor with Mod+Enter.</p>
      {#if draftRestored}
        <p class="muted">Draft restored. It has not been run.</p>
      {/if}
    {:else}
      {@const rowCount = `${rows.length} ${rows.length === 1 ? "row" : "rows"}`}
      {#if previewRequest}
        <p class="muted" role="status">Loading more…</p>
      {:else if previewState === "incomplete"}
        <p class="muted" role="status">Preview incomplete. Showing {rowCount}.</p>
      {:else if previewState === "limited" && rows.length === 0}
        <p class="muted" role="status">
          The first row exceeds the estimated 512 KiB batch limit. Select fewer columns.
        </p>
      {:else if previewState === "limited"}
        <p class="muted" role="status">
          Showing the first {rowCount}. More rows exist.
          Each batch holds up to 100 rows or an estimated 512 KiB.
          The preview holds up to 1,000 rows or an estimated 8 MiB.
        </p>
      {:else if rows.length === 0}
        <p class="muted">No rows returned.</p>
      {/if}
      {#key resultVersion}
        <ResultsGrid
          bind:this={resultsGrid}
          columns={headers}
          {rows}
          ariaLabel="Query results"
          {onCellFocusChange}
          {onCellContextMenu}
        />
      {/key}
    {/if}
  </div>
</section>

<style>
  .query-panel {
    font-family: system-ui, sans-serif;
    color: #e2e8f0;
    display: flex;
    flex-direction: column;
    gap: 0.85rem;
    flex: 1 1 auto;
    min-height: min-content;
  }
  h2 {
    margin: 0;
    font-size: 1.1rem;
    text-transform: capitalize;
  }
  .editor {
    display: flex;
    flex-direction: column;
    gap: 0.5rem;
  }
  .sql {
    width: 100%;
    box-sizing: border-box;
    font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
    font-size: 0.9rem;
    resize: vertical;
    padding: 0.6rem;
    color: #e2e8f0;
    background: #0f172a;
    border: 1px solid #334155;
    border-radius: 0.4rem;
  }
  .sql:focus-visible {
    outline: 2px solid #60a5fa;
    outline-offset: 2px;
  }
  .actions {
    display: flex;
    align-items: center;
    gap: 0.5rem;
    flex-wrap: wrap;
  }
  button {
    font: inherit;
    padding: 0.35rem 0.85rem;
    border: 1px solid #334155;
    border-radius: 0.4rem;
    background: #1e293b;
    color: #e2e8f0;
    cursor: pointer;
  }
  button:hover:not(:disabled) {
    background: #273449;
  }
  button:disabled {
    opacity: 0.55;
    cursor: default;
  }
  button.primary {
    background: #1d4ed8;
    border-color: #1d4ed8;
  }
  button.primary:hover:not(:disabled) {
    background: #2563eb;
  }
  .export-group {
    display: flex;
    flex-wrap: wrap;
    max-width: 100%;
    align-items: center;
    gap: 0.4rem;
    margin-left: auto;
  }
  select {
    font: inherit;
    padding: 0.3rem;
    color: #e2e8f0;
    background: #1e293b;
    border: 1px solid #334155;
    border-radius: 0.4rem;
  }
  .sr-only {
    position: absolute;
    width: 1px;
    height: 1px;
    padding: 0;
    margin: -1px;
    overflow: hidden;
    clip: rect(0, 0, 0, 0);
    white-space: nowrap;
    border: 0;
  }
  .muted {
    color: #94a3b8;
  }
  .error {
    color: #fca5a5;
    word-break: break-word;
  }
  .export-msg {
    color: #86efac;
    word-break: break-word;
  }
  .draft-notice {
    color: #fbbf24;
    word-break: break-word;
  }
  .review-backdrop {
    position: fixed;
    inset: 0;
    z-index: 25;
    background: rgba(0, 0, 0, 0.5);
  }
  .review-dialog {
    position: fixed;
    top: clamp(3.5rem, 12vh, 20vh);
    left: 50%;
    transform: translateX(-50%);
    z-index: 30;
    width: min(40rem, calc(100vw - 3rem));
    max-height: calc(100vh - 8rem);
    overflow-y: auto;
    box-sizing: border-box;
    display: flex;
    flex-direction: column;
    gap: 0.6rem;
    padding: 1rem 1.1rem;
    background: #0f172a;
    border: 1px solid #334155;
    border-radius: 0.5rem;
    box-shadow: 0 12px 32px rgba(0, 0, 0, 0.5);
    font-family: system-ui, sans-serif;
    color: #e2e8f0;
  }
  .review-dialog:focus-visible {
    outline: 2px solid #60a5fa;
    outline-offset: -2px;
  }
  .review-dialog h3 {
    margin: 0;
    font-size: 1.05rem;
  }
  .review-meta {
    margin: 0;
    display: flex;
    gap: 0.5rem;
    align-items: baseline;
  }
  .engine-badge,
  .class-badge {
    font-size: 0.72rem;
    padding: 0.1rem 0.5rem;
    border: 1px solid #334155;
    border-radius: 0.6rem;
    color: #cbd5e1;
  }
  .class-badge {
    color: #fbbf24;
    border-color: #92400e;
  }
  .statement {
    margin: 0;
    resize: vertical;
    font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
    font-size: 0.85rem;
    padding: 0.6rem;
    background: #111827;
    border: 1px solid #1f2937;
    border-radius: 0.4rem;
    color: #e2e8f0;
    white-space: pre;
    overflow: auto;
  }
  .statement:focus-visible {
    outline: 2px solid #60a5fa;
    outline-offset: -2px;
  }
  .destructive-warning {
    margin: 0;
    color: #fca5a5;
    word-break: break-word;
  }
  .typed-label {
    font-size: 0.85rem;
    color: #cbd5e1;
  }
  .typed-input {
    font: inherit;
    font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
    padding: 0.4rem 0.6rem;
    color: #e2e8f0;
    background: #111827;
    border: 1px solid #334155;
    border-radius: 0.4rem;
  }
  .review-note {
    margin: 0;
    font-size: 0.78rem;
    color: #94a3b8;
  }
  .review-actions {
    display: flex;
    justify-content: flex-end;
    gap: 0.5rem;
  }
  .elevate {
    align-self: flex-start;
  }
  .results {
    flex: 1 1 auto;
    min-height: min-content;
    display: flex;
    flex-direction: column;
    overflow: hidden;
    border: 1px solid #1f2937;
    border-radius: 0.4rem;
    background: #0f172a;
  }

  @media (forced-colors: active) {
    .review-dialog {
      border: 1px solid CanvasText;
    }
    .engine-badge,
    .class-badge {
      border: 1px solid ButtonBorder;
    }
    .statement {
      border: 1px solid CanvasText;
    }
    .typed-input {
      border: 1px solid ButtonBorder;
    }
    .sql:focus-visible {
      outline: 2px solid ButtonText;
    }
  }
</style>
