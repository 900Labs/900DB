<script lang="ts">
  import { modalSurface, cycleDialog } from "../lib/modal";
  import { listHistory } from "../lib/ipc";

  // Honest Settings dialog (SPRINT-026b / M1 packet 9 part 3), opened by
  // `app.settings` (File menu + palette; enabled always — local-only, no
  // connection or update check on open). It contains EXACTLY the three
  // sections that describe real behavior today — activity history (live
  // entry count, cap statement, clear-all through the same registry dispatch
  // + inline confirmation as the Activity panel), the local-only storage
  // statement, and the draft-restore statement. No placeholder controls for
  // preferences that do not exist yet. Modal WAI-ARIA dialog: focus trap,
  // Escape closes (an open inline confirm consumes Escape first), focus
  // restores to the opener on close.
  let {
    open,
    historyVersion,
    onCommand,
    onClose,
  }: {
    open: boolean;
    historyVersion: number;
    onCommand?: (commandId: string) => void;
    onClose: () => void;
  } = $props();

  let entryCount = $state<number | null>(null);
  let confirmClear = $state(false);
  let dialogEl = $state<HTMLElement | null>(null);
  let savedFocus: HTMLElement | null = null;
  let wasOpen = false;

  let generation = 0;
  async function refreshCount(): Promise<void> {
    const request = ++generation;
    try {
      const count = (await listHistory(100)).length;
      if (request === generation) entryCount = count;
    } catch {
      if (request === generation) entryCount = null;
    }
  }

  $effect(() => {
    if (open && !wasOpen) {
      savedFocus =
        document.activeElement instanceof HTMLElement ? document.activeElement : null;
      confirmClear = false;
      queueMicrotask(() => dialogEl?.focus());
    }
    wasOpen = open;
  });

  // Fetch the live entry count on open and after every history change while
  // open (the App bumps `historyVersion` after executed statements and
  // clears). Event-driven only — no timers.
  $effect(() => {
    if (open && historyVersion >= 0) {
      void refreshCount();
    }
  });

  function close(): void {
    const el = savedFocus;
    savedFocus = null;
    onClose();
    if (el && el.isConnected) queueMicrotask(() => el.focus());
  }

  function requestClear(): void {
    confirmClear = true;
  }

  function cancelClear(): void {
    confirmClear = false;
  }

  // The confirmed clear dispatches the REGISTRY command — the App performs
  // the IPC, surfaces the transient status, and bumps `historyVersion`,
  // which re-fetches the count here.
  function confirmClearAction(): void {
    confirmClear = false;
    onCommand?.("activity.clear_history");
  }

  // The dialog owns the keyboard while open: an open inline confirm consumes
  // Escape (cancel the confirm, never the dialog); otherwise Escape closes
  // the dialog, and Tab cycles inside the dialog (focus trap). Every key is
  // stopped from reaching the App-level accelerators underneath.
  function onKeydown(event: KeyboardEvent): void {
    event.stopPropagation();
    if (event.key === "Escape") {
      event.preventDefault();
      if (confirmClear) {
        cancelClear();
        return;
      }
      close();
      return;
    }
    cycleDialog(event, dialogEl);
  }
</script>

{#if open}
  <div class="backdrop" aria-hidden="true"></div>
  <div
    class="settings-dialog"
    use:modalSurface
    role="dialog"
    aria-modal="true"
    aria-label="Settings"
    tabindex="-1"
    bind:this={dialogEl}
    onkeydown={onKeydown}
  >
    <h3>Settings</h3>

    <section aria-label="Activity">
      <h4>Activity</h4>
      {#if entryCount === null}
        <p>History is unavailable right now.</p>
      {:else}
        <p>Entries kept locally: {entryCount}.</p>
      {/if}
      <p>Activity keeps the last 100 saved entries. Clearing Activity keeps your draft.</p>
      {#if confirmClear}
        <p class="confirm" role="alert">
          Clear all activity?
          <button type="button" class="danger" onclick={confirmClearAction}>
            Clear
          </button>
          <button type="button" onclick={cancelClear}>Cancel</button>
        </p>
      {:else}
        <button type="button" onclick={requestClear}>Clear all activity…</button>
      {/if}
    </section>

    <section aria-label="Storage">
      <h4>Storage</h4>
      <p>Drafts and Activity can contain SQL. Exports go to the folder you choose.</p>
    </section>

    <section aria-label="Drafts">
      <h4>Drafts</h4>
      <p>One draft is shared across databases. The last saved text reopens without running. Close and macOS Quit try to save edits first. If saving fails, keep editing or discard the changes. The limit is 64 KiB.</p>
    </section>

    <div class="actions">
      <button type="button" class="primary" onclick={close}>Close</button>
    </div>
  </div>
{/if}

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    z-index: 25;
    background: rgba(0, 0, 0, 0.5);
  }
  .settings-dialog {
    position: fixed;
    top: clamp(3.5rem, 12vh, 20vh);
    left: 50%;
    transform: translateX(-50%);
    z-index: 30;
    width: min(34rem, calc(100vw - 3rem));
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
  .settings-dialog:focus-visible {
    outline: 2px solid #60a5fa;
    outline-offset: -2px;
  }
  h3 {
    margin: 0;
    font-size: 1.05rem;
  }
  h4 {
    margin: 0 0 0.25rem;
    font-size: 0.85rem;
  }
  section {
    border: 1px solid #1f2937;
    border-radius: 0.4rem;
    padding: 0.6rem 0.7rem;
  }
  section p {
    margin: 0 0 0.4rem;
    font-size: 0.85rem;
    color: #cbd5e1;
    word-break: break-word;
  }
  section p:last-child {
    margin-bottom: 0;
  }
  button {
    font: inherit;
    padding: 0.25rem 0.7rem;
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
  button.primary {
    background: #1d4ed8;
    border-color: #1d4ed8;
  }
  button.primary:hover {
    background: #2563eb;
  }
  .confirm {
    display: flex;
    align-items: center;
    gap: 0.4rem;
    flex-wrap: wrap;
    color: #fca5a5;
  }
  .actions {
    display: flex;
    justify-content: flex-end;
  }

  @media (forced-colors: active) {
    .settings-dialog,
    section {
      border: 1px solid CanvasText;
    }
  }
</style>
