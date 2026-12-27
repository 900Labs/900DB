<script lang="ts">
  import { flushSync } from "svelte";
  import { modalSurface } from "../lib/modal";
  import { availability } from "../lib/menu-model";
  import type { AvailabilityContext, ItemState, PaletteCommand } from "../lib/menu-model";
  import type { ObjectInfo } from "../lib/ipc";

  // Modal command palette (SPRINT-021 / M1-11). Pure present + dispatch: it
  // renders cached props (registry commands, cached objects, cached help
  // topics) and dispatches via callbacks — it performs NO fetch and NO IPC of
  // its own. Command availability goes through the SAME `availability()`
  // evaluator the MenuBar uses (no policy fork); disabled entries show their
  // safe reason and stay inert.
  let {
    open,
    context,
    commands,
    objects = [],
    helpTopics = [],
    onCommand,
    onSelectObject,
    onSelectHelpTopic,
    onClose,
  }: {
    open: boolean;
    context: AvailabilityContext;
    commands: readonly PaletteCommand[];
    objects?: ObjectInfo[];
    helpTopics?: { title: string; location: string }[];
    onCommand?: (commandId: string) => void;
    onSelectObject?: (name: string) => void;
    onSelectHelpTopic?: (location: string) => void;
    onClose: () => void;
  } = $props();

  const LISTBOX_ID = "command-palette-listbox";

  interface CommandEntry {
    type: "command";
    key: string;
    label: string;
    shortcut?: string;
    commandId: string;
    state: ItemState;
  }

  interface ObjectEntry {
    type: "object";
    key: string;
    label: string;
    kind: string;
    name: string;
  }

  interface HelpEntry {
    type: "help";
    key: string;
    label: string;
    location: string;
  }

  type Entry = CommandEntry | ObjectEntry | HelpEntry;

  let query = $state("");
  let activeIndex = $state(0);
  let inputEl = $state<HTMLInputElement | null>(null);
  let savedFocus: HTMLElement | null = null;
  let wasOpen = false;

  let allEntries = $derived.by<Entry[]>(() => {
    const out: Entry[] = [];
    for (const command of commands) {
      out.push({
        type: "command",
        key: `command:${command.id}`,
        label: command.label,
        shortcut: command.shortcut,
        commandId: command.id,
        state: availability(command.id, context),
      });
    }
    for (const obj of objects) {
      out.push({
        type: "object",
        key: `object:${obj.name}`,
        label: obj.name,
        kind: obj.kind,
        name: obj.name,
      });
    }
    for (const topic of helpTopics) {
      out.push({
        type: "help",
        key: `help:${topic.location}`,
        label: topic.title,
        location: topic.location,
      });
    }
    return out;
  });

  let filtered = $derived.by<Entry[]>(() => {
    const q = query.trim().toLowerCase();
    if (q === "") return allEntries;
    return allEntries.filter((e) => e.label.toLowerCase().includes(q));
  });

  $effect(() => {
    if (activeIndex > filtered.length - 1) activeIndex = 0;
  });

  $effect(() => {
    if (open && !wasOpen) {
      savedFocus =
        document.activeElement instanceof HTMLElement ? document.activeElement : null;
      query = "";
      activeIndex = 0;
      queueMicrotask(() => inputEl?.focus());
    }
    wasOpen = open;
  });

  $effect(() => {
    if (open && filtered[activeIndex]) {
      document.getElementById(optionId(activeIndex))?.scrollIntoView({ block: "nearest" });
    }
  });

  function optionId(index: number): string {
    return `command-palette-option-${index}`;
  }

  function groupLabel(type: Entry["type"]): string {
    if (type === "command") return "Commands";
    if (type === "object") return "Objects";
    return "Help";
  }

  function restoreFocus(): void {
    const el = savedFocus;
    savedFocus = null;
    if (el && el.isConnected) el.focus();
  }

  function close(): void {
    flushSync(onClose);
    restoreFocus();
  }

  function choose(index: number): void {
    const entry = filtered[index];
    if (entry === undefined) return;
    if (entry.type === "command") {
      if (!entry.state.enabled) return;
      close();
      onCommand?.(entry.commandId);
      return;
    }
    if (entry.type === "object") {
      close();
      onSelectObject?.(entry.name);
      return;
    }
    close();
    onSelectHelpTopic?.(entry.location);
  }

  function onInputKeydown(event: KeyboardEvent): void {
    event.stopPropagation();
    if (event.isComposing || event.defaultPrevented) return;
    const n = filtered.length;
    switch (event.key) {
      case "ArrowDown":
        event.preventDefault();
        if (n > 0) activeIndex = (activeIndex + 1) % n;
        break;
      case "ArrowUp":
        event.preventDefault();
        if (n > 0) activeIndex = (activeIndex - 1 + n) % n;
        break;
      case "Home":
        event.preventDefault();
        if (n > 0) activeIndex = 0;
        break;
      case "End":
        event.preventDefault();
        if (n > 0) activeIndex = n - 1;
        break;
      case "Enter":
        event.preventDefault();
        if (n > 0) choose(activeIndex);
        break;
      case "Escape":
        event.preventDefault();
        close();
        break;
      case "Tab":
        event.preventDefault();
        close();
        break;
      default:
        break;
    }
  }

  function onInput(event: Event): void {
    query = (event.target as HTMLInputElement).value;
    activeIndex = 0;
  }

  function onOptionKeydown(event: KeyboardEvent, index: number): void {
    if (event.key === "Enter" || event.key === " ") {
      event.preventDefault();
      choose(index);
    }
  }
</script>

{#if open}
  <div class="palette-backdrop" aria-hidden="true"></div>
  <div
    class="palette"
    role="dialog"
    aria-modal="true"
    aria-label="Command palette"
    tabindex="-1"
    use:modalSurface
    onkeydown={onInputKeydown}
  >
    <input
      type="text"
      class="palette-input"
      role="combobox"
      aria-expanded="true"
      aria-controls={LISTBOX_ID}
      aria-autocomplete="list"
      aria-activedescendant={filtered.length > 0 ? optionId(activeIndex) : undefined}
      aria-label="Search commands, objects, and help"
      bind:this={inputEl}
      value={query}
      oninput={onInput}
    />
    <ul id={LISTBOX_ID} class="palette-listbox" role="listbox" aria-label="Palette results">
      {#if filtered.length === 0}
        <li class="empty" role="presentation">No matches.</li>
      {:else}
        {#each filtered as entry, index (entry.key)}
          {#if index === 0 || filtered[index - 1].type !== entry.type}
            <li role="presentation" class="group-header">{groupLabel(entry.type)}</li>
          {/if}
          <li
            id={optionId(index)}
            role="option"
            aria-selected={index === activeIndex ? "true" : "false"}
            aria-disabled={entry.type === "command" && !entry.state.enabled ? "true" : "false"}
            class="option"
            class:active={index === activeIndex}
            class:disabled={entry.type === "command" && !entry.state.enabled}
            onclick={() => choose(index)}
            onkeydown={(e) => onOptionKeydown(e, index)}
          >
            <span class="label">{entry.label}</span>
            {#if entry.type === "command" && entry.shortcut}
              <span class="shortcut" aria-hidden="true">{entry.shortcut}</span>
            {:else if entry.type === "object"}
              <span class="object-kind">{entry.kind}</span>
            {/if}
            {#if entry.type === "command" && !entry.state.enabled && entry.state.reason}
              <span class="reason">{entry.state.reason}</span>
            {/if}
          </li>
        {/each}
      {/if}
    </ul>
  </div>
{/if}

<style>
  /* Keep the safety strips visible under the input-blocking backdrop. */
  .palette-backdrop {
    position: fixed;
    inset: 0;
    z-index: 25;
    background: rgba(0, 0, 0, 0.5);
  }
  .palette {
    position: fixed;
    top: clamp(3.5rem, 15vh, 25vh);
    left: 50%;
    transform: translateX(-50%);
    z-index: 30;
    width: min(34rem, calc(100vw - 3rem));
    max-height: calc(100dvh - clamp(3.5rem, 15vh, 25vh) - 2.5rem);
    display: flex;
    flex-direction: column;
    background: #0f172a;
    border: 1px solid #334155;
    border-radius: 0.5rem;
    box-shadow: 0 12px 32px rgba(0, 0, 0, 0.5);
    font-family: system-ui, sans-serif;
    color: #e2e8f0;
  }
  .palette-input {
    font: inherit;
    padding: 0.65rem 0.85rem;
    border: none;
    border-bottom: 1px solid #1f2937;
    border-radius: 0.5rem 0.5rem 0 0;
    background: #1e293b;
    color: #e2e8f0;
    outline: none;
  }
  .palette-input:focus-visible {
    outline: 2px solid #60a5fa;
    outline-offset: -2px;
  }
  .palette-listbox {
    margin: 0;
    padding: 0.25rem 0;
    scroll-padding-block: 0.25rem;
    list-style: none;
    max-height: 45vh;
    overflow-y: auto;
  }
  .group-header {
    padding: 0.35rem 0.85rem 0.15rem;
    font-size: 0.7rem;
    text-transform: uppercase;
    letter-spacing: 0.06em;
    color: #94a3b8;
  }
  .option {
    flex-wrap: wrap;
    display: flex;
    align-items: baseline;
    gap: 0.5rem;
    padding: 0.4rem 0.85rem;
    cursor: pointer;
  }
  .option.active {
    background: #1e293b;
    outline: 2px solid #60a5fa;
    outline-offset: -2px;
  }
  .option.disabled {
    cursor: default;
    color: #a5b4c8;
  }
  .option.disabled:hover {
    background: transparent;
  }
  .option:focus-visible {
    outline: 2px solid #60a5fa;
    outline-offset: -2px;
  }
  .label {
    flex: 1;
    word-break: break-word;
  }
  .shortcut,
  .object-kind {
    font-size: 0.7rem;
    color: #a5b4c8;
    white-space: nowrap;
  }
  .reason {
    display: block;
    width: 100%;
    margin-top: 0.1rem;
    font-size: 0.7rem;
    color: #94a3b8;
    font-style: italic;
  }
  .empty {
    padding: 0.6rem 0.85rem;
    color: #94a3b8;
  }

  @media (forced-colors: active) {
    .palette {
      border: 1px solid CanvasText;
    }
    .option.active {
      border: 1px solid Highlight;
    }
    .palette-input:focus-visible {
      outline: 2px solid ButtonText;
    }
  }
</style>
