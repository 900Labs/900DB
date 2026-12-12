<script lang="ts">
  import { listHistory } from "../lib/ipc";
  import type { HistoryEntry } from "../lib/ipc";

  // Local activity panel (SPRINT-026b / M1 packet 9 part 3). Non-modal
  // bottom region inside the main landmark: it stacks in the layout (never
  // an overlay, never covering the status strip or banner), focus moves into
  // it on open, and Escape does NOT close it (close via the toggle button,
  // View menu, or palette). Content is the NATIVE local history only —
  // executed statements with their native kind/outcome tags. Refresh is
  // event-driven: the list loads when the panel opens and re-loads whenever
  // `historyVersion` changes (bumped by the App after every executed
  // statement and after a clear) — no polling, no timers. Clearing is NOT a
  // direct IPC shortcut: the button dispatches the registry command
  // `activity.clear_history` through the same path as the menu and palette,
  // behind a small inline confirmation.
  let {
    open,
    connected,
    historyVersion,
    onCommand,
  }: {
    open: boolean;
    connected: boolean;
    historyVersion: number;
    onCommand?: (commandId: string) => void;
  } = $props();

  const HISTORY_LIST_LIMIT = 100;

  let entries = $state<HistoryEntry[]>([]);
  let listFailed = $state(false);
  let confirmClear = $state(false);
  let panelEl = $state<HTMLElement | null>(null);
  let clearButton = $state<HTMLButtonElement>();
  let cancelButton = $state<HTMLButtonElement>();
  let wasOpen = false;

  // Native kind/outcome tags are short fixed labels; map them to their
  // display forms without inventing classes of our own.
  function kindLabel(kind: string): string {
    if (kind === "data_write") return "data write";
    if (kind === "schema_change") return "schema change";
    return kind;
  }

  function outcomeLabel(outcome: string): string {
    return outcome;
  }

  // Locale-safe local time (the epoch seconds the native row carries).
  function timeLabel(executedAt: number): string {
    return new Date(executedAt * 1000).toLocaleTimeString();
  }

  let generation = 0;
  async function refresh(): Promise<void> {
    const request = ++generation;
    try {
      const latest = await listHistory(HISTORY_LIST_LIMIT);
      if (request !== generation) return;
      entries = latest;
      listFailed = false;
    } catch {
      if (request !== generation) return;
      entries = [];
      listFailed = true;
    }
  }

  // Focus moves into the panel when it opens (non-modal: it never traps).
  $effect(() => {
    if (open && !wasOpen) {
      confirmClear = false;
      queueMicrotask(() => panelEl?.focus());
    }
    wasOpen = open;
  });

  // Load on open and refresh on every version bump while open — the only
  // fetch paths this component has. Reading `historyVersion` in the
  // condition registers the dependency; nothing here schedules timers.
  $effect(() => {
    if (open && connected && historyVersion >= 0) {
      void refresh();
    }
  });

  function requestClear(): void {
    confirmClear = true;
    queueMicrotask(() => cancelButton?.focus());
  }

  function dismissClear(): void {
    confirmClear = false;
    queueMicrotask(() => clearButton?.focus());
  }

  // The confirmed clear dispatches the REGISTRY command — the App performs
  // the IPC and bumps `historyVersion`, which refreshes this list.
  function confirmClearAction(): void {
    dismissClear();
    onCommand?.("activity.clear_history");
  }

  function onPanelKeydown(event: KeyboardEvent): void {
    if (confirmClear && event.key === "Escape") {
      event.preventDefault();
      dismissClear();
    }
  }
</script>

{#if open}
  <!-- The panel is a labelled landmark region that hosts ONE keyboard rule:
       Escape cancels an open inline confirm (it never closes the non-modal
       panel). The listener on the non-interactive section is deliberate. -->
  <!-- The region itself scrolls so it needs a tab stop even after focus leaves it. -->
  <!-- svelte-ignore a11y_no_noninteractive_element_interactions, a11y_no_noninteractive_tabindex -->
  <section
    class="activity-panel"
    aria-label="Activity"
    tabindex="0"
    bind:this={panelEl}
    onkeydown={onPanelKeydown}
  >
    <header class="panel-header">
      <h3>Activity</h3>
      {#if confirmClear}
        <span class="confirm">
          <span class="confirm-text" id="activity-confirm">Clear all activity?</span>
          <button type="button" class="danger" aria-describedby="activity-confirm" onclick={confirmClearAction}>
            Clear
          </button>
          <button
            type="button"
            bind:this={cancelButton}
            aria-describedby="activity-confirm"
            onclick={dismissClear}
          >Cancel</button>
        </span>
      {:else if connected}
        <button type="button" class="clear" bind:this={clearButton} onclick={requestClear}>
          Clear…
        </button>
      {/if}
    </header>
    {#if !connected}
      <p class="muted">Connect to a database to see activity.</p>
    {:else if listFailed}
      <p class="muted">Activity list is unavailable right now.</p>
    {:else if entries.length === 0}
      <p class="muted">No activity yet.</p>
    {:else}
      <ul class="activity-list">
        {#each entries as entry, index (index)}
          <li class="activity-row">
            <span class="sql" title={entry.sql}>{entry.sql}</span>
            <span class="chip" data-kind={entry.kind}>{kindLabel(entry.kind)}</span>
            <span class="outcome" data-outcome={entry.outcome}>
              {outcomeLabel(entry.outcome)}
            </span>
            <span class="time">{timeLabel(entry.executed_at)}</span>
          </li>
        {/each}
      </ul>
    {/if}
  </section>
{/if}

<style>
  .activity-panel {
    flex: 0 0 auto;
    /* Leave room for the editor and results even with a full history. */
    max-height: min(14rem, 34%);
    box-sizing: border-box;
    margin: 0 var(--workspace-padding) var(--workspace-padding);
    border: 1px solid #1f2937;
    border-radius: 0.4rem;
    background: #0f172a;
    color: #e2e8f0;
    font-family: system-ui, sans-serif;
    font-size: 0.85rem;
    overflow: auto;
  }
  .activity-panel:focus-visible {
    outline: 2px solid #60a5fa;
    outline-offset: -2px;
  }
  .panel-header, .confirm, .activity-row {
    flex-wrap: wrap;
  }
  .panel-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 0.75rem;
    padding: 0.4rem 0.7rem;
    border-bottom: 1px solid #1f2937;
  }
  h3 {
    margin: 0;
    font-size: 0.85rem;
    font-weight: 600;
  }
  button {
    font: inherit;
    padding: 0.2rem 0.6rem;
    border: 1px solid #334155;
    border-radius: 0.4rem;
    background: #1e293b;
    color: #e2e8f0;
    cursor: pointer;
  }
  button:hover:not(:disabled) {
    background: #273449;
  }
  button:focus-visible {
    outline: 2px solid #60a5fa;
    outline-offset: 1px;
  }
  button.danger {
    color: #fca5a5;
    border-color: #7f1d1d;
  }
  .confirm {
    display: inline-flex;
    align-items: center;
    gap: 0.4rem;
  }
  .confirm-text {
    color: #fca5a5;
  }
  .muted {
    margin: 0;
    padding: 0.6rem 0.7rem;
    color: #94a3b8;
  }
  .activity-list {
    margin: 0;
    padding: 0;
    list-style: none;
  }
  .activity-row {
    display: flex;
    align-items: baseline;
    gap: 0.6rem;
    padding: 0.3rem 0.7rem;
    border-bottom: 1px solid #111827;
  }
  .activity-row:last-child {
    border-bottom: none;
  }
  /* Visually truncated statement text; the full text stays in the DOM (and
     in the title attribute) so assistive technology and hover reach it. */
  .sql {
    flex: 1 1 6rem;
    min-width: 0;
    font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .chip,
  .outcome {
    flex: 0 0 auto;
    font-size: 0.72rem;
    padding: 0.05rem 0.45rem;
    border: 1px solid #334155;
    border-radius: 0.6rem;
    color: #cbd5e1;
  }
  .outcome[data-outcome="failed"] {
    color: #fca5a5;
    border-color: #7f1d1d;
  }
  .outcome[data-outcome="succeeded"] {
    color: #86efac;
    border-color: #14532d;
  }
  .time {
    flex: 0 0 auto;
    font-size: 0.72rem;
    color: #a5b4c8;
  }

  @media (forced-colors: active) {
    .activity-panel {
      border: 1px solid CanvasText;
    }
    .chip,
    .outcome {
      border: 1px solid ButtonBorder;
    }
  }
</style>
