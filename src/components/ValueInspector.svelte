<script lang="ts">
  import { modalSurface, cycleDialog } from "../lib/modal";
  import type { DbValue } from "../lib/dbvalue";
  import { renderDbValue } from "../lib/dbvalue";
  import {
    copyDisplayText,
    copyRawText,
    copyTypedText,
    typedJson,
    utf8ByteLength,
  } from "../lib/copy-forms";
  import { copyText } from "../lib/copy";
  import { binaryFacts } from "../lib/value-inspector";

  // Bounded value inspector (SPRINT-030, `data.inspect_value`): a modal
  // WAI-ARIA dialog showing the FOCUSED cell's full value — the grid display
  // truncates visually, this never does — with honest size truth (chars +
  // UTF-8 bytes of the exact value; values are pre-bounded by the native
  // cell ceiling, so sizes are stated and "truncated" is never claimed).
  // The display/raw/typed forms come from the SHARED SPRINT-029 copy
  // helpers verbatim (binary raw is replaced by an honest decoded-length +
  // bounded hex panel); copy buttons reuse the same helpers with the same
  // denials and show their transient status inside the dialog. Untrusted
  // value text renders through Svelte text interpolation ONLY — no
  // innerHTML, no linkification, URLs stay text — and nothing here invokes
  // IPC, logs, or errors. The dialog owns the keyboard while open (focus
  // trap whose selector INCLUDES the textareas — the SPRINT-023c lesson;
  // Escape closes; focus restores to the cell that opened it).
  let {
    open,
    value,
    column,
    rowIndex,
    restoreFocusTo = null,
    onClose,
  }: {
    open: boolean;
    value: DbValue;
    column: string;
    /** 1-based display row number of the inspected cell. */
    rowIndex: number;
    /**
     * The cell element to return focus to on close. The opening surface
     * (context menu, menubar popup, palette) unmounts mid-transition, so the
     * captured opener can be stale; the tracked cell is the honest target
     * and the capture stays the fallback.
     */
    restoreFocusTo?: HTMLElement | null;
    onClose: () => void;
  } = $props();

  let dialogEl = $state<HTMLElement | null>(null);
  let savedFocus: HTMLElement | null = null;
  let wasOpen = false;
  let status = $state<string | null>(null);

  $effect(() => {
    if (open && !wasOpen) {
      savedFocus = document.activeElement instanceof HTMLElement ? document.activeElement : null;
      status = null;
      queueMicrotask(() => dialogEl?.focus());
    }
    wasOpen = open;
  });

  let displayText = $derived(renderDbValue(value));
  let binary = $derived(binaryFacts(value));
  let rawOutcome = $derived(binary === null ? copyRawText(value) : null);
  // NULL's raw copy form is the documented empty string; the raw SECTION
  // shows the honest "null" placeholder so an empty field is never mistaken
  // for missing data (the copy button still copies the shared form).
  let rawText = $derived(
    rawOutcome !== null && rawOutcome.ok ? (value.kind === "null" ? "null" : rawOutcome.text) : "",
  );
  let typedText = $derived(typedJson(value));
  let sizeTruth = $derived(
    binary !== null
      ? `${binary.decodedBytes} bytes (decoded). Values are bounded by the native cell ceiling (64 KiB).`
      : `${displayText.length} characters, ${utf8ByteLength(displayText)} UTF-8 bytes. Values are bounded by the native cell ceiling (64 KiB).`,
  );

  function close(): void {
    const el =
      restoreFocusTo !== null && restoreFocusTo !== undefined && restoreFocusTo.isConnected
        ? restoreFocusTo
        : savedFocus;
    savedFocus = null;
    onClose();
    if (el && el.isConnected) queueMicrotask(() => el.focus());
  }

  type CopyForm = "display" | "raw" | "typed";

  const COPY_FORM_STATUS: Record<CopyForm, string> = {
    display: "Copied display value.",
    raw: "Copied raw value.",
    typed: "Copied typed value.",
  };

  // The SAME shared helpers and denial reasons as the grid/Data/palette
  // copy commands; only the status line lives inside the dialog.
  async function copyForm(form: CopyForm): Promise<void> {
    const outcome =
      form === "display"
        ? copyDisplayText(value)
        : form === "raw"
          ? copyRawText(value)
          : copyTypedText(value);
    if (!outcome.ok) {
      status = outcome.reason;
      return;
    }
    const ok = await copyText(outcome.text);
    status = ok ? COPY_FORM_STATUS[form] : "Copy failed.";
  }

  // The dialog owns the keyboard while open: Escape closes, Tab cycles
  // inside the dialog (focus trap over buttons AND textareas), and every
  // key is stopped from reaching the App-level accelerators underneath.
  function onKeydown(event: KeyboardEvent): void {
    event.stopPropagation();
    if (event.key === "Escape") {
      event.preventDefault();
      close();
      return;
    }
    cycleDialog(event, dialogEl);
  }
</script>

{#if open}
  <div class="backdrop" aria-hidden="true"></div>
  <div
    class="inspector-dialog"
    use:modalSurface
    role="dialog"
    aria-modal="true"
    aria-label="Inspect value — {column} (row {rowIndex})"
    tabindex="-1"
    bind:this={dialogEl}
    onkeydown={onKeydown}
  >
    <h3>Inspect value — {column} (row {rowIndex})</h3>

    <section aria-label="Display form">
      <h4>Display</h4>
      <textarea
        class="value-text"
        readonly
        wrap="off"
        rows="6"
        aria-label="Full display form"
        value={displayText}></textarea>
      <p class="size-truth">{sizeTruth}</p>
    </section>

    {#if binary !== null}
      <section aria-label="Binary value">
        <h4>Binary</h4>
        <p class="binary-note">
          <span>Binary value — there is no honest raw text form.</span>
          <span>Decoded byte length: {binary.decodedBytes} bytes.</span>
        </p>
        {#if binary.hex !== null}
          <p class="hex-label">{binary.hexLabel}</p>
          <pre class="hex">{binary.hex}</pre>
        {:else}
          <p class="binary-note">Hex preview is unavailable for streamed binary values.</p>
        {/if}
      </section>
    {:else if rawOutcome !== null && rawOutcome.ok}
      <section aria-label="Raw form">
        <h4>Raw</h4>
        <textarea
          class="value-text"
          readonly
          wrap="off"
          rows="3"
          aria-label="Raw text form"
          value={rawText}></textarea>
      </section>
    {:else if rawOutcome !== null}
      <section aria-label="Raw form">
        <h4>Raw</h4>
        <p class="binary-note">{rawOutcome.reason}</p>
      </section>
    {/if}

    <section aria-label="Typed form">
      <h4>Typed</h4>
      <textarea
        class="value-text"
        readonly
        wrap="off"
        rows="3"
        aria-label="Typed JSON form"
        value={typedText}></textarea>
    </section>

    <div class="copy-actions">
      <button type="button" onclick={() => void copyForm("display")}> Copy display value </button>
      <button type="button" onclick={() => void copyForm("raw")}> Copy raw value </button>
      <button type="button" onclick={() => void copyForm("typed")}> Copy typed value </button>
      <button type="button" class="primary" onclick={close}>Close</button>
    </div>
    {#if status}
      <p class="inspector-status" role="status">{status}</p>
    {/if}
  </div>
{/if}

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    z-index: 25;
    background: rgba(0, 0, 0, 0.5);
  }
  .inspector-dialog {
    position: fixed;
    top: clamp(3.5rem, 10vh, 18vh);
    left: 50%;
    transform: translateX(-50%);
    z-index: 30;
    width: min(44rem, calc(100vw - 3rem));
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
  .inspector-dialog:focus-visible {
    outline: 2px solid #60a5fa;
    outline-offset: -2px;
  }
  h3 {
    margin: 0;
    font-size: 1.05rem;
    word-break: break-word;
  }
  section {
    border: 1px solid #1f2937;
    border-radius: 0.4rem;
    padding: 0.6rem 0.7rem;
  }
  h4 {
    margin: 0 0 0.25rem;
    font-size: 0.85rem;
  }
  .value-text {
    margin: 0;
    width: 100%;
    box-sizing: border-box;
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
  .value-text:focus-visible {
    outline: 2px solid #60a5fa;
    outline-offset: -2px;
  }
  .size-truth,
  .binary-note,
  .hex-label {
    margin: 0.4rem 0 0;
    font-size: 0.78rem;
    color: #94a3b8;
    word-break: break-word;
  }
  .hex {
    margin: 0.3rem 0 0;
    max-height: 12rem;
    overflow: auto;
    font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
    font-size: 0.75rem;
    line-height: 1.35;
    padding: 0.5rem 0.6rem;
    background: #111827;
    border: 1px solid #1f2937;
    border-radius: 0.4rem;
    color: #cbd5e1;
  }
  .copy-actions {
    display: flex;
    justify-content: flex-end;
    gap: 0.5rem;
    flex-wrap: wrap;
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
  button.primary {
    background: #1d4ed8;
    border-color: #1d4ed8;
  }
  button.primary:hover {
    background: #2563eb;
  }
  .inspector-status {
    margin: 0;
    font-size: 0.8rem;
    color: #86efac;
    word-break: break-word;
  }

  @media (forced-colors: active) {
    .inspector-dialog,
    section,
    .hex {
      border: 1px solid CanvasText;
    }
    button {
      border: 1px solid ButtonBorder;
    }
  }
</style>
