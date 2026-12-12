<script lang="ts">
  import { MENUS, MENU_MODEL, MENU_LABELS, availability, visibleMenuItems } from "../lib/menu-model";
  import type { AvailabilityContext, ItemState } from "../lib/menu-model";

  let {
    context,
    blocked = false,
    onCommand,
  }: {
    context: AvailabilityContext;
    blocked?: boolean;
    onCommand?: (commandId: string) => void;
  } = $props();

  let bar: HTMLElement;
  let activeTrigger = $state<string>(MENUS[0]);
  let openMenuId = $state<string | null>(null);
  const triggerRefs = $state<Record<string, HTMLButtonElement | null>>({});
  const itemRefs = $state<Record<string, HTMLLIElement | null>>({});
  let focusedItemIndex = $state(0);

  function menuItems(menuId: string) {
    const menu = MENU_MODEL.find((m) => m.id === menuId);
    return menu ? visibleMenuItems(menu) : [];
  }

  function itemKey(menuId: string, index: number) {
    return `${menuId}:${index}`;
  }

  function stateFor(itemId: string): ItemState {
    return availability(itemId, context);
  }

  function triggerLabel(menuId: string): string {
    return MENU_LABELS[menuId as (typeof MENUS)[number]] ?? menuId;
  }

  function focusTrigger(menuId: string) {
    const el = triggerRefs[menuId];
    if (el) el.focus();
  }

  function openMenu(menuId: string) {
    activeTrigger = menuId;
    openMenuId = menuId;
    focusedItemIndex = 0;
  }

  function closeMenu(restoreFocus: boolean) {
    const restoring = openMenuId;
    openMenuId = null;
    if (restoreFocus && restoring !== null) {
      queueMicrotask(() => focusTrigger(restoring));
    }
  }

  function invokeItem(itemId: string) {
    const state = stateFor(itemId);
    if (!state.enabled) return;
    const menuId = openMenuId;
    closeMenu(false);
    if (menuId) focusTrigger(menuId);
    onCommand?.(itemId);
  }

  function onTriggerClick(menuId: string) {
    if (openMenuId === menuId) {
      closeMenu(true);
    } else {
      openMenu(menuId);
      queueMicrotask(() => {
        const key = itemKey(menuId, 0);
        const el = itemRefs[key];
        if (el) el.focus();
      });
    }
  }

  function onTriggerKeydown(event: KeyboardEvent, menuId: string, index: number) {
    switch (event.key) {
      case "Enter":
      case " ":
        event.preventDefault();
        openMenu(menuId);
        queueMicrotask(() => {
          const key = itemKey(menuId, 0);
          const el = itemRefs[key];
          if (el) el.focus();
        });
        break;
      case "ArrowDown":
        event.preventDefault();
        openMenu(menuId);
        queueMicrotask(() => {
          const key = itemKey(menuId, 0);
          const el = itemRefs[key];
          if (el) el.focus();
        });
        break;
      case "ArrowRight": {
        event.preventDefault();
        const next = (index + 1) % MENUS.length;
        const nextId = MENUS[next];
        focusTrigger(nextId);
        break;
      }
      case "ArrowLeft": {
        event.preventDefault();
        const prev = (index - 1 + MENUS.length) % MENUS.length;
        const prevId = MENUS[prev];
        focusTrigger(prevId);
        break;
      }
      case "Escape":
        event.preventDefault();
        closeMenu(true);
        break;
      case "Home":
        event.preventDefault();
        focusTrigger(MENUS[0]);
        break;
      case "End":
        event.preventDefault();
        focusTrigger(MENUS[MENUS.length - 1]);
        break;
      case "Tab":
        closeMenu(false);
        break;
      default:
        break;
    }
  }

  function onItemKeydown(event: KeyboardEvent, menuId: string, index: number) {
    const items = menuItems(menuId);
    switch (event.key) {
      case "ArrowDown": {
        event.preventDefault();
        const next = (focusedItemIndex + 1) % items.length;
        focusedItemIndex = next;
        const el = itemRefs[itemKey(menuId, next)];
        if (el) el.focus();
        break;
      }
      case "ArrowUp": {
        event.preventDefault();
        const prev = (focusedItemIndex - 1 + items.length) % items.length;
        focusedItemIndex = prev;
        const el = itemRefs[itemKey(menuId, prev)];
        if (el) el.focus();
        break;
      }
      case "Home": {
        event.preventDefault();
        focusedItemIndex = 0;
        const el = itemRefs[itemKey(menuId, 0)];
        if (el) el.focus();
        break;
      }
      case "End": {
        event.preventDefault();
        focusedItemIndex = items.length - 1;
        const el = itemRefs[itemKey(menuId, items.length - 1)];
        if (el) el.focus();
        break;
      }
      case "Enter":
      case " ": {
        event.preventDefault();
        const itemId = items[index].id;
        invokeItem(itemId);
        break;
      }
      case "Escape":
        event.preventDefault();
        closeMenu(true);
        break;
      case "Tab":
        closeMenu(false);
        break;
      case "ArrowRight":
      case "ArrowLeft": {
        event.preventDefault();
        const direction = event.key === "ArrowRight" ? 1 : -1;
        const menuIndex = MENUS.indexOf(menuId as (typeof MENUS)[number]);
        const nextMenu = MENUS[(menuIndex + direction + MENUS.length) % MENUS.length];
        openMenu(nextMenu);
        queueMicrotask(() => {
          focusTrigger(nextMenu);
          const el = itemRefs[itemKey(nextMenu, 0)];
          if (el) el.focus();
        });
        break;
      }
      default:
        break;
    }
  }

  function onMenubarKeydown(event: KeyboardEvent) {
    if (blocked || event.defaultPrevented || event.isComposing || event.shiftKey ||
        event.ctrlKey || event.metaKey || event.key !== "F10") return;
    event.preventDefault();
    closeMenu(false);
    focusBar();
  }

  function dismissOutside(event: Event) {
    if (event.target instanceof Node && !bar?.contains(event.target)) closeMenu(false);
  }

  function positionPopup(popup: HTMLElement) {
    function position() {
      const trigger = popup.previousElementSibling?.getBoundingClientRect();
      if (!trigger) return;
      popup.style.left = Math.max(0, Math.min(trigger.left, window.innerWidth - popup.offsetWidth)) + "px";
      popup.style.top = trigger.bottom + "px";
      popup.style.maxHeight = Math.max(0, window.innerHeight - trigger.bottom - 4) + "px";
    }
    position();
    window.addEventListener("resize", position);
    return { destroy: () => window.removeEventListener("resize", position) };
  }

  export function focusBar(): void {
    if (MENUS.length > 0) focusTrigger(MENUS[0]);
  }

  export function isOpen(): boolean {
    return openMenuId !== null;
  }

  export function close(): void {
    closeMenu(true);
  }
</script>

<svelte:window
  onkeydown={onMenubarKeydown}
  onpointerdown={dismissOutside}
  onfocusin={dismissOutside}
  onblur={() => closeMenu(false)}
/>

<div
  class="menubar"
  role="menubar"
  aria-orientation="horizontal"
  bind:this={bar}
  data-region="menubar"
>
  {#each MENUS as menuId, menuIndex (menuId)}
    <div class="menu">
      <button
        type="button"
        role="menuitem"
        aria-haspopup="menu"
        aria-expanded={openMenuId === menuId}
        aria-disabled={false}
        tabindex={menuId === activeTrigger ? 0 : -1}
        onfocus={() => (activeTrigger = menuId)}
        bind:this={triggerRefs[menuId]}
        onclick={() => onTriggerClick(menuId)}
        onkeydown={(e) => onTriggerKeydown(e, menuId, menuIndex)}
      >
        {triggerLabel(menuId)}
      </button>
      {#if openMenuId === menuId}
        <ul
          class="popup"
          use:positionPopup
          role="menu"
          aria-label={triggerLabel(menuId)}
          tabindex="-1"
        >
          {#each menuItems(menuId) as item, itemIndex (item.id)}
            {@const state = stateFor(item.id)}
            {@const key = itemKey(menuId, itemIndex)}
            <li
              role="menuitem"
              aria-disabled={!state.enabled}
              title={state.reason ?? ""}
              tabindex="-1"
              bind:this={itemRefs[key]}
              onclick={() => invokeItem(item.id)}
              onkeydown={(e) => onItemKeydown(e, menuId, itemIndex)}
            >
              <span class="label">{item.label}</span>
              {#if item.shortcut}
                <span class="shortcut" aria-hidden="true">{item.shortcut}</span>
              {/if}
              {#if !state.enabled && state.reason}
                <span class="reason">{state.reason}</span>
              {/if}
            </li>
          {/each}
        </ul>
      {/if}
    </div>
  {/each}
</div>

<style>
  .menubar {
    display: flex;
    align-items: stretch;
    gap: 0;
    background: #0f172a;
    border-bottom: 1px solid #1f2937;
    color: #e2e8f0;
    font-family: system-ui, sans-serif;
    font-size: 0.85rem;
    padding: 0 0.5rem;
  }
  @media (max-width: 40rem) {
    .menubar {
      padding: 0;
      flex-wrap: wrap;
    }
    .menu button {
      padding-inline: 0.35rem;
    }
  }
  button {
    appearance: none;
    background: transparent;
    border: none;
    color: inherit;
    font: inherit;
    padding: 0.45rem 0.7rem;
    cursor: pointer;
    border-radius: 0.3rem;
  }
  button:hover,
  button:focus-visible {
    background: #1e293b;
    outline: 2px solid #60a5fa;
    outline-offset: -2px;
  }
  button[aria-expanded="true"] {
    background: #1e293b;
  }
  .popup {
    position: fixed;
    box-sizing: border-box;
    overflow: auto;
    z-index: 50;
    width: min(21rem, calc(100vw - 1rem));
    margin: 0;
    padding: 0.25rem 0;
    list-style: none;
    background: #0f172a;
    border: 1px solid #1f2937;
    border-radius: 0.35rem;
    box-shadow: 0 8px 24px rgba(0, 0, 0, 0.45);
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
</style>