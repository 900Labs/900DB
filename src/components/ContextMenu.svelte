<script module lang="ts">
  import type { ItemState } from "../lib/menu-model";

  // Generic ARIA-menu context popup (SPRINT-022 / M1-11/12). Pure present +
  // dispatch, mirroring the CommandPalette contract: it renders item specs
  // whose state came from the SHARED `availability()` evaluator and leaves
  // through callback props — no fetch, no IPC, no target queries inside.

  export interface ContextMenuItem {
    id: string;
    label: string;
    shortcut?: string;
    state: ItemState;
  }

  export interface ContextMenuPosition {
    x: number;
    y: number;
  }

  /**
   * Clamp a menu's top-left corner into the viewport so the popup never
   * renders off-screen. Pure helper (unit-tested): `margin` keeps a small
   * inset, and menus larger than the viewport collapse to the margin instead
   * of overflowing backwards.
   */
  export function clampToViewport(
    x: number,
    y: number,
    width: number,
    height: number,
    viewportWidth: number,
    viewportHeight: number,
    margin = 4,
  ): ContextMenuPosition {
    const maxX = Math.max(margin, viewportWidth - width - margin);
    const maxY = Math.max(margin, viewportHeight - height - margin);
    return {
      x: Math.min(Math.max(x, margin), maxX),
      y: Math.min(Math.max(y, margin), maxY),
    };
  }
</script>

<script lang="ts">
  let {
    items,
    label,
    position = null,
    anchor = null,
    onCommand,
    onClose,
  }: {
    items: ContextMenuItem[];
    label: string;
    position?: ContextMenuPosition | null;
    anchor?: HTMLElement | null;
    onCommand?: (commandId: string) => void;
    onClose: () => void;
  } = $props();

  let menuEl = $state<HTMLUListElement | null>(null);
  const itemRefs = $state<Record<string, HTMLLIElement | null>>({});
  let savedFocus: HTMLElement | null = null;
  let closed = false;

  // Focus-on-open (ARIA menu pattern): remember the trigger ONCE and move
  // focus to the first ENABLED item; when nothing is enabled the menu itself
  // hosts focus so Escape/Tab still work. The capture must not re-run when
  // the items recompute while open — otherwise the trigger would be lost —
  // so the effect keeps no reactive dependencies (the item scan happens
  // inside the microtask, outside tracking).
  let opened = false;
  $effect(() => {
    if (opened) return;
    opened = true;
    savedFocus = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    queueMicrotask(() => {
      const firstEnabled = items.findIndex((item) => item.state.enabled);
      if (firstEnabled >= 0) {
        itemRefs[items[firstEnabled].id]?.focus();
      } else {
        menuEl?.focus();
      }
    });
  });

  // Position once on open: pointer coordinates (right-click) or anchored
  // below the focused element (Shift+F10 / ContextMenu key), clamped to the
  // viewport so the banner/status strips stay covered only transiently at
  // worst.
  $effect(() => {
    const el = menuEl;
    if (el === null) return;
    let x = 0;
    let y = 0;
    if (position !== null) {
      x = position.x;
      y = position.y;
    } else if (anchor !== null && anchor.isConnected) {
      const rect = anchor.getBoundingClientRect();
      x = rect.left;
      y = rect.bottom + 2;
    }
    const clamped = clampToViewport(
      x,
      y,
      el.offsetWidth,
      el.offsetHeight,
      window.innerWidth,
      window.innerHeight,
    );
    el.style.left = `${clamped.x}px`;
    el.style.top = `${clamped.y}px`;
  });

  function close(restoreFocus: boolean): void {
    if (closed) return;
    closed = true;
    if (restoreFocus) {
      const el = savedFocus;
      if (el && el.isConnected) el.focus();
    }
    onClose();
  }

  function invoke(index: number): void {
    const item = items[index];
    if (item === undefined || !item.state.enabled) return;
    onCommand?.(item.id);
    close(true);
  }

  function focusIndex(index: number): void {
    itemRefs[items[index].id]?.focus();
  }

  function handleKey(event: KeyboardEvent, index: number | null): void {
    const count = items.length;
    const current = index ?? -1;
    switch (event.key) {
      case "ArrowDown":
        event.preventDefault();
        event.stopPropagation();
        if (count > 0) focusIndex((current + 1 + count) % count);
        break;
      case "ArrowUp":
        event.preventDefault();
        event.stopPropagation();
        if (count > 0) focusIndex((current - 1 + count) % count);
        break;
      case "Home":
        event.preventDefault();
        event.stopPropagation();
        if (count > 0) focusIndex(0);
        break;
      case "End":
        event.preventDefault();
        event.stopPropagation();
        if (count > 0) focusIndex(count - 1);
        break;
      case "Enter":
      case " ":
        event.preventDefault();
        event.stopPropagation();
        if (index !== null) invoke(index);
        break;
      case "Escape":
        event.preventDefault();
        event.stopPropagation();
        close(true);
        break;
      case "Tab":
        event.stopPropagation();
        close(true);
        break;
      default:
        // Swallow remaining keys so global accelerators (menubar F10, F1,
        // F6, Mod+K) do not fire underneath an open context menu.
        event.stopPropagation();
        break;
    }
  }

  function onWindowPointerDown(event: PointerEvent): void {
    const target = event.target;
    if (target instanceof Node && menuEl !== null && menuEl.contains(target)) {
      return;
    }
    close(true);
  }

  function onWindowBlur(): void {
    close(false);
  }
</script>

<svelte:window onpointerdown={onWindowPointerDown} onblur={onWindowBlur} />

<ul
  bind:this={menuEl}
  class="context-menu"
  role="menu"
  aria-label={label}
  tabindex="-1"
  onkeydown={(e) => handleKey(e, null)}
>
  {#each items as item, index (item.id)}
    <li
      role="menuitem"
      aria-disabled={!item.state.enabled}
      title={item.state.reason ?? ""}
      tabindex="-1"
      bind:this={itemRefs[item.id]}
      onclick={() => invoke(index)}
      onkeydown={(e) => handleKey(e, index)}
    >
      <span class="label">{item.label}</span>
      {#if item.shortcut}
        <span class="shortcut" aria-hidden="true">{item.shortcut}</span>
      {/if}
      {#if !item.state.enabled && item.state.reason}
        <span class="reason">{item.state.reason}</span>
      {/if}
    </li>
  {/each}
</ul>

<style>
  .context-menu {
    position: fixed;
    z-index: 60;
    width: min(21rem, calc(100vw - 1rem));
    max-height: calc(100dvh - 1rem);
    box-sizing: border-box;
    overflow: auto;
    margin: 0;
    padding: 0.25rem 0;
    list-style: none;
    background: #0f172a;
    border: 1px solid #1f2937;
    border-radius: 0.35rem;
    box-shadow: 0 8px 24px rgba(0, 0, 0, 0.45);
    color: #e2e8f0;
    font-family: system-ui, sans-serif;
    font-size: 0.85rem;
  }
  li {
    flex-wrap: wrap;
    display: flex;
    align-items: baseline;
    gap: 0.5rem;
    padding: 0.4rem 0.7rem;
    cursor: pointer;
    border-radius: 0.25rem;
    margin: 0 0.15rem;
  }
  li:focus-visible,
  li:hover {
    background: #1e293b;
    outline: 2px solid #60a5fa;
    outline-offset: -2px;
  }
  li[aria-disabled="true"] {
    cursor: default;
    color: #a5b4c8;
  }
  li[aria-disabled="true"]:hover {
    background: transparent;
  }
  .label {
    flex: 1;
    word-break: break-word;
  }
  .shortcut {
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

  @media (forced-colors: active) {
    .context-menu {
      border: 1px solid CanvasText;
    }
    li:focus-visible,
    li:hover {
      border: 1px solid ButtonText;
    }
  }
</style>
