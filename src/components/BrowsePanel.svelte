<script lang="ts">
  import { untrack } from "svelte";
  import type { ObjectInfo } from "../lib/ipc";
  import { browsePage, cancelOperation, describeObject } from "../lib/ipc";
  import { allocateRequestId } from "../lib/operation-request";
  import type { DbValue } from "../lib/dbvalue";
  import type { FocusedCell } from "../lib/results-grid";
  import ResultsGrid from "./ResultsGrid.svelte";
  import { availability } from "../lib/menu-model";
  import type { AvailabilityContext } from "../lib/menu-model";

  let {
    sessionId,
    sessionClosing,
    isCurrentSession,
    object,
    commandContext,
    onCancelBeforeRead,
    onStatementExecuted,
    onCellFocusChange,
    onCellContextMenu,
  }: {
    sessionId: string;
    sessionClosing: boolean;
    isCurrentSession: (id: string) => boolean;
    object: ObjectInfo;
    onCancelBeforeRead?: () => void;
    onStatementExecuted?: () => void;
    commandContext: AvailabilityContext;
    onCellFocusChange?: (active: boolean) => void;
    onCellContextMenu?: (
      anchor: HTMLElement | null,
      position: { x: number; y: number } | null,
    ) => void;
  } = $props();

  let columns = $state<ObjectInfo["columns"]>([]);
  let partialColumns = $state(false);
  let rows = $state<DbValue[][]>([]);
  let resultColumns = $state<string[]>([]);
  let page = $state(0);
  let truncated = $state(false);
  let paging = $state("unstable");
  let totalKnown = $state(false);
  let hasPage = $state(false);
  let loading = $state(false);
  let error = $state<string | null>(null);
  let columnError = $state<string | null>(null);
  let filterColumn = $state("");
  let filterValue = $state("");
  let sortColumn = $state("");
  let sortDirection = $state("asc");
  let filterInput = $state<HTMLInputElement | null>(null);
  let filterSelect = $state<HTMLSelectElement | null>(null);
  let sortSelect = $state<HTMLSelectElement | null>(null);
  let grid: ResultsGrid | null = $state(null);
  let generation = 0;
  let requestId = $state<number | null>(null);
  let cancelAttempt = $state<symbol | null>(null);

  let canLoadPage = $derived(availability("data.refresh_page", commandContext).enabled);
  let canLoadPrevious = $derived(availability("data.previous_page", commandContext).enabled);
  let canLoadNext = $derived(availability("data.next_page", commandContext).enabled);

  $effect(() => {
    if (!hasPage) onCellFocusChange?.(false);
  });

  export function operationActive(): boolean {
    return loading;
  }

  export function pageRequestId(): number | null {
    return requestId;
  }

  export function cancellationPending(): boolean {
    return cancelAttempt !== null;
  }

  export async function cancel(): Promise<void> {
    const sid = sessionId;
    if (!loading || sessionClosing || !isCurrentSession(sid)) return;
    if (requestId === null) {
      // The metadata lookup has no interactive operation to interrupt.
      // Invalidate its reply so it cannot start a page read afterward.
      generation++;
      loading = false;
      onCancelBeforeRead?.();
      return;
    }
    const target = requestId;
    const attempt = Symbol();
    error = null;
    // The acknowledgement alone cannot tell us whether the page finished.
    cancelAttempt = attempt;
    try {
      await cancelOperation(sid, { requestId: target });
    } catch (e) {
      if (
        cancelAttempt === attempt && requestId === target && loading &&
        !sessionClosing && isCurrentSession(sid)
      ) {
        cancelAttempt = null;
        error = toMessage(e);
      }
    }
  }

  export function pagePosition(): NonNullable<AvailabilityContext["browsePosition"]> {
    return { previous: page > 0, next: truncated };
  }

  $effect.pre(() => {
    const sid = sessionId;
    const target = object;
    columns = target.columns;
    partialColumns = target.column_metadata_truncated === true;
    resetOptions();
    rows = [];
    resultColumns = [];
    page = 0;
    truncated = false;
    paging = "unstable";
    totalKnown = false;
    hasPage = false;
    loading = false;
    error = null;
    columnError = null;
    // View controls and the closing flag are read by load, but only a new
    // object or session should automatically open a page.
    untrack(() => void load(sid, target, 0));
    return () => {
      generation++;
      requestId = null;
    };
  });

  $effect.pre(() => {
    if (sessionClosing) {
      // An unsuccessful close can leave this session open, but its old
      // requests must stay invalidated even after the controls re-enable.
      generation++;
      loading = false;
      requestId = null;
      cancelAttempt = null;
    }
  });

  function toMessage(e: unknown): string {
    if (typeof e === "string") return e;
    if (e instanceof Error) return e.message;
    return String(e);
  }

  function resetOptions(): void {
    filterColumn = "";
    filterValue = "";
    sortColumn = "";
    sortDirection = "asc";
  }

  async function load(sid: string, target: ObjectInfo, nextPage: number): Promise<void> {
    if (sessionClosing || !isCurrentSession(sid)) return;
    const request = ++generation;
    const { name } = target;
    const filter = filterColumn || null;
    const value = filter ? filterValue : null;
    const sort = sortColumn || null;
    const direction = sort ? sortDirection : null;
    const ownsReply = () =>
      request === generation &&
      sessionId === sid &&
      object === target &&
      !sessionClosing &&
      isCurrentSession(sid);
    loading = true;
    cancelAttempt = null;
    error = null;
    columnError = null;
    requestId = null;
    try {
      if (columns.length === 0 && !partialColumns) {
        try {
          const detailed = await describeObject(sid, name);
          if (!ownsReply()) return;
          columns = detailed.columns;
          partialColumns = detailed.column_metadata_truncated === true;
        } catch (e) {
          if (!ownsReply()) return;
          // A browse page can still succeed because the adapter describes
          // the object as part of that command.
          columnError = toMessage(e);
        }
      }
      requestId = allocateRequestId();
      const result = await browsePage(sid, name, filter, value, sort, direction, nextPage, requestId);
      if (!ownsReply()) return;
      if (!Array.isArray(result.rows) || !Array.isArray(result.columns) ||
          result.columns.some((column) => typeof column !== "string")) {
        throw new Error("Invalid Browse result.");
      }
      error = null;
      resultColumns = result.columns;
      rows = result.rows;
      page = result.page;
      truncated = result.truncated;
      paging = result.paging;
      totalKnown = result.total_known;
      hasPage = true;
      onStatementExecuted?.();
    } catch (e) {
      if (!ownsReply()) return;
      error = toMessage(e);
      rows = [];
      resultColumns = [];
      hasPage = false;
    } finally {
      if (ownsReply()) {
        requestId = null;
        cancelAttempt = null;
        loading = false;
      }
    }
  }

  function applyView(): void {
    if (!canLoadPage) return;
    void load(sessionId, object, 0);
  }

  export function refreshPage(): void {
    if (!canLoadPage) return;
    void load(sessionId, object, page);
  }

  export function resetView(): void {
    if (!canLoadPage) return;
    resetOptions();
    void load(sessionId, object, 0);
  }

  export function nextPage(): void {
    if (!canLoadNext) return;
    void load(sessionId, object, page + 1);
  }

  export function previousPage(): void {
    if (!canLoadPrevious) return;
    void load(sessionId, object, page - 1);
  }

  export function focusFilter(): void {
    if (filterInput && !filterInput.disabled) filterInput.focus();
    else filterSelect?.focus();
  }

  export function focusSort(): void {
    sortSelect?.focus();
  }

  export function openContextMenuForFocused(): boolean {
    return grid?.openContextMenuForFocused() ?? false;
  }

  export function focusedCellValue(): DbValue | null {
    return grid?.focusedCellValue() ?? null;
  }

  export function focusedCellTarget(): FocusedCell | null {
    return grid?.focusedCellTarget() ?? null;
  }
</script>

<section class="browse-panel">
  <h2>Browse {object.kind}: {object.name}</h2>
  <p class="banner" role="status">
    Offset paging is unstable. Row order may change between pages.
    {#if !totalKnown}
      Total is unknown. Browse never counts the table.
    {/if}
    A page holds up to 100 rows or an estimated 512 KiB. Wide rows can fill a page sooner.
  </p>

  {#if partialColumns}
    <p class="banner" role="status" id="column-limit">
      Column details are incomplete. Filter and sort may omit columns.
    </p>
  {/if}
  <div class="toolbar">
    <label>
      Filter
      <select
        bind:this={filterSelect}
        bind:value={filterColumn}
        aria-label="Filter column"
        aria-describedby={partialColumns ? "column-limit" : undefined}
      >
        <option value="">(none)</option>
        {#each columns as col (col.name)}
          <option value={col.name}>{col.name}</option>
        {/each}
      </select>
    </label>
    <input
      type="text"
      bind:this={filterInput}
      bind:value={filterValue}
      aria-label="Filter value"
      placeholder="equals…"
      disabled={filterColumn === ""}
    />
    <label>
      Sort
      <select
        bind:this={sortSelect}
        bind:value={sortColumn}
        aria-label="Sort column"
        aria-describedby={partialColumns ? "column-limit" : undefined}
      >
        <option value="">(none)</option>
        {#each columns as col (col.name)}
          <option value={col.name}>{col.name}</option>
        {/each}
      </select>
    </label>
    <select bind:value={sortDirection} aria-label="Sort direction" disabled={sortColumn === ""}>
      <option value="asc">Ascending</option>
      <option value="desc">Descending</option>
    </select>
    <button type="button" class="primary" onclick={applyView} disabled={!canLoadPage}>
      Apply
    </button>
    <button type="button" onclick={resetView} disabled={!canLoadPage}>Reset</button>
    <span class="pager">
      <button
        type="button"
        onclick={previousPage}
        disabled={!canLoadPrevious}
      >
        Previous
      </button>
      <span>Page {page + 1}</span>
      <button type="button" onclick={nextPage} disabled={!canLoadNext}>
        Next
      </button>
    </span>
  </div>

  {#if error}
    <p class="error" role="alert">{error}</p>
  {:else if columnError}
    <p class="error" role="alert">Could not load filter and sort columns. {columnError}</p>
  {/if}

  <div class="results">
    {#if loading && rows.length === 0}
      <p class="muted">Loading page…</p>
    {:else if !hasPage}
      {#if error === null}
        <p class="muted">Refresh the page to load rows.</p>
      {/if}
    {:else if resultColumns.length === 0 && rows.length === 0}
      <p class="muted" role="status">No rows on this page.</p>
    {:else}
      {#if truncated}
        <p class="muted" role="status">
          Showing {rows.length} {rows.length === 1 ? "row" : "rows"}; more rows may exist after this page.
        </p>
      {:else}
        <p class="muted" role="status">
          End of this browse result ({rows.length} {rows.length === 1 ? "row" : "rows"} on the page).
        </p>
      {/if}
      {#if paging === "unstable"}
        <p class="muted">Paging method: unstable offset.</p>
      {/if}
      {#key rows}
        <ResultsGrid
          bind:this={grid}
          columns={resultColumns}
          {rows}
          ariaLabel="Browse results"
          {onCellFocusChange}
          {onCellContextMenu}
        />
      {/key}
    {/if}
  </div>
</section>

<style>
  .browse-panel {
    font-family: system-ui, sans-serif;
    color: #e2e8f0;
    display: flex;
    flex-direction: column;
    gap: 0.75rem;
    flex: 1 1 auto;
    min-height: min-content;
  }
  h2 {
    overflow-wrap: anywhere;
    margin: 0;
    font-size: 1.1rem;
    text-transform: capitalize;
  }
  .banner {
    margin: 0;
    color: #fbbf24;
    font-size: 0.85rem;
  }
  .toolbar {
    display: flex;
    flex-wrap: wrap;
    gap: 0.45rem;
    align-items: center;
  }
  label, input, select {
    max-width: 100%;
    min-width: 0;
    box-sizing: border-box;
  }
  label {
    display: flex;
    gap: 0.3rem;
    align-items: center;
    font-size: 0.85rem;
  }
  select,
  input,
  button {
    font: inherit;
    padding: 0.3rem 0.55rem;
    border: 1px solid #334155;
    border-radius: 0.35rem;
    background: #1e293b;
    color: #e2e8f0;
  }
  button {
    cursor: pointer;
  }
  button:disabled,
  input:disabled,
  select:disabled {
    opacity: 0.55;
    cursor: default;
  }
  button.primary {
    background: #1d4ed8;
    border-color: #1d4ed8;
  }
  .pager {
    flex-wrap: wrap;
    display: flex;
    align-items: center;
    gap: 0.4rem;
    margin-left: auto;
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
  .muted {
    color: #94a3b8;
    padding: 0.5rem 0.6rem;
    margin: 0;
  }
  .error {
    color: #fca5a5;
    word-break: break-word;
  }
</style>
