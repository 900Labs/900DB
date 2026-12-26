<script lang="ts">
  import { tick, untrack } from "svelte";
  import { SvelteMap, SvelteSet } from "svelte/reactivity";
  import type { ObjectInfo } from "../lib/ipc";
  import { describeObject, discover } from "../lib/ipc";

  let {
    sessionId,
    sessionClosing,
    isCurrentSession,
    onSelect,
    onOpenObject,
    onObjectsChange,
    onObjectContextMenu,
  }: {
    sessionId: string;
    sessionClosing: boolean;
    isCurrentSession: (id: string) => boolean;
    onSelect?: (obj: ObjectInfo) => void;
    onOpenObject?: (obj: ObjectInfo) => void;
    onObjectsChange?: (objects: ObjectInfo[]) => void;
    onObjectContextMenu?: (
      obj: ObjectInfo,
      anchor: HTMLElement | null,
      position: { x: number; y: number } | null,
    ) => void;
  } = $props();

  let objects = $state<ObjectInfo[]>([]);
  let loading = $state(true);
  let discovered = $state(false);
  let loadError = $state<string | null>(null);
  let truncated = $state(false);
  const expanded = new SvelteSet<string>();
  const describing = new SvelteSet<string>();
  const columnErrors = new SvelteMap<string, string>();
  let selected = $state<string | null>(null);
  let generation = 0;

  // Roving-tabindex focus for the ARIA tree. The focused treeitem carries
  // tabindex=0; every other treeitem is tabindex=-1. We track focus by the
  // flat, visible ordering of treeitems (objects then, when expanded, their
  // columns), so ArrowUp/Down/Home/End move between siblings and into/out of
  // expanded groups naturally.
  let focusKey = $state<string | null>(null);
  const itemRefs = $state<Record<string, HTMLLIElement | null>>({});

  function itemKey(kind: string, name: string): string {
    return `${kind}:${name}`;
  }

  function columnKey(parent: string, column: string): string {
    // A dot can belong to either quoted identifier.
    return itemKey("column", JSON.stringify([parent, column]));
  }

  // Ordered list of currently-visible treeitem keys + the ObjectInfo they
  // resolve to (null for column leaves, which are not selectable).
  interface VisibleItem {
    key: string;
    obj: ObjectInfo | null;
    isObject: boolean;
    parentName: string | null;
  }

  let visibleItems = $derived<VisibleItem[]>(buildVisibleItems());

  function buildVisibleItems(): VisibleItem[] {
    const out: VisibleItem[] = [];
    for (const obj of objects) {
      const k = itemKey(obj.kind, obj.name);
      out.push({ key: k, obj, isObject: true, parentName: null });
      if (expanded.has(obj.name)) {
        for (const col of obj.columns) {
          const ck = columnKey(obj.name, col.name);
          out.push({ key: ck, obj: null, isObject: false, parentName: obj.name });
        }
      }
    }
    return out;
  }

  function focusByKey(key: string): void {
    focusKey = key;
    const el = itemRefs[key];
    if (el) el.focus();
  }

  function indexOf(key: string): number {
    return visibleItems.findIndex((v) => v.key === key);
  }

  function onTreeKeydown(event: KeyboardEvent): void {
    const list = visibleItems;
    if (list.length === 0) return;
    const current = focusKey !== null ? indexOf(focusKey) : -1;
    switch (event.key) {
      case "ArrowDown": {
        event.preventDefault();
        const next = current === -1 ? 0 : Math.min(current + 1, list.length - 1);
        focusByKey(list[next].key);
        break;
      }
      case "ArrowUp": {
        event.preventDefault();
        const next = current === -1 ? 0 : Math.max(current - 1, 0);
        focusByKey(list[next].key);
        break;
      }
      case "Home": {
        event.preventDefault();
        focusByKey(list[0].key);
        break;
      }
      case "End": {
        event.preventDefault();
        focusByKey(list[list.length - 1].key);
        break;
      }
      case "ArrowRight": {
        event.preventDefault();
        const item = current === -1 ? null : list[current];
        if (item && item.isObject && item.obj) {
          if (!expanded.has(item.obj.name) || columnErrors.has(item.obj.name)) {
            if (sessionClosing || loading) break;
            expanded.add(item.obj.name);
            void ensureColumns(item.obj.name);
            queueMicrotask(() => focusByKey(item.key));
          } else {
            const child = list.find((v) => v.parentName === item.obj!.name);
            if (child) focusByKey(child.key);
          }
        }
        break;
      }
      case "ArrowLeft": {
        event.preventDefault();
        const item = current === -1 ? null : list[current];
        if (item && item.isObject && item.obj && expanded.delete(item.obj.name)) {
          queueMicrotask(() => focusByKey(item.key));
        } else if (item && !item.isObject && item.parentName) {
          const parentKey = itemKey(
            objects.find((o) => o.name === item.parentName)!.kind,
            item.parentName!,
          );
          focusByKey(parentKey);
        }
        break;
      }
      case "Enter":
      case " ": {
        if (event.ctrlKey || event.metaKey || event.altKey || event.isComposing) break;
        event.preventDefault();
        const item = current === -1 ? null : list[current];
        if (item && item.isObject && item.obj) {
          choose(item.obj);
          onOpenObject?.(item.obj);
        }
        break;
      }
      case "F10":
      case "ContextMenu": {
        // Shift+F10 / the platform context-menu key open the object menu for
        // the focused treeitem (anchored). Plain F10 stays with the menubar;
        // column leaves and empty areas keep default behavior (no menu).
        // stopPropagation keeps the menubar's window-level F10 handler from
        // stealing focus underneath. The open itself is the SAME exported
        // path the `view.context_menu` dispatch uses (SPRINT-027).
        if (event.key === "F10" && !event.shiftKey) break;
        if (openContextMenuForFocused()) {
          event.preventDefault();
          event.stopPropagation();
        }
        break;
      }
      default:
        break;
    }
  }

  function toMessage(e: unknown): string {
    if (typeof e === "string") return e;
    if (e instanceof Error) return e.message;
    return String(e);
  }

  function toggle(name: string) {
    if (sessionClosing || loading || expanded.delete(name)) return;
    expanded.add(name);
    void ensureColumns(name);
  }

  function ownsReply(sid: string, request: number): boolean {
    return request === generation && sid === sessionId && !sessionClosing && isCurrentSession(sid);
  }

  async function ensureColumns(name: string): Promise<void> {
    const sid = sessionId;
    const request = generation;
    const obj = objects.find((o) => o.name === name);
    if (
      !ownsReply(sid, request) ||
      obj === undefined ||
      obj.columns.length > 0 ||
      obj.column_metadata_truncated ||
      describing.has(name)
    )
      return;
    describing.add(name);
    columnErrors.delete(name);
    try {
      const detailed = await describeObject(sid, name);
      if (!ownsReply(sid, request)) return;
      objects = objects.map((o) =>
        o.name === name
          ? {
              ...o,
              columns: detailed.columns,
              column_metadata_truncated: detailed.column_metadata_truncated,
            }
          : o,
      );
      onObjectsChange?.(objects);
    } catch (e) {
      if (ownsReply(sid, request)) columnErrors.set(name, toMessage(e));
    } finally {
      if (ownsReply(sid, request)) describing.delete(name);
    }
  }

  function choose(obj: ObjectInfo) {
    selected = obj.name;
    focusKey = itemKey(obj.kind, obj.name);
    onSelect?.(obj);
  }

  // The single open path for the focused object treeitem's context menu,
  // shared by the Shift+F10 / ContextMenu key branch above and the App's
  // `view.context_menu` dispatch: select + focus the focused treeitem (so
  // the shared availability mirror and the menu's focus-restore trigger
  // agree with it), then hand the anchored open request to the App's single
  // context-menu instance. Returns whether an open request was issued;
  // cached-only — nothing here fetches or invokes.
  export function openContextMenuForFocused(): boolean {
    const list = visibleItems;
    const current = focusKey !== null ? indexOf(focusKey) : -1;
    const item = current === -1 ? null : list[current];
    if (item === null || !item.isObject || item.obj === null) return false;
    choose(item.obj);
    focusByKey(item.key);
    onObjectContextMenu?.(item.obj, itemRefs[item.key] ?? null, null);
    return true;
  }

  // Programmatic select + reveal used by the command palette (App routes the
  // cached-object pick through the same selection path as a tree click).
  export function selectObject(name: string): void {
    const obj = objects.find((o) => o.name === name);
    if (obj) choose(obj);
  }

  // Right-click accelerator on an OBJECT treeitem row (never a column leaf:
  // the handler lives on the row, so right-clicks on nested column children
  // do not bubble into it): select + focus the target so the shared
  // availability mirror and the menu's focus-restore trigger agree with it,
  // then hand the open request to the App's single context-menu instance.
  // Cached-only — nothing here fetches or invokes.
  function onContextMenu(event: MouseEvent, obj: ObjectInfo): void {
    event.preventDefault();
    choose(obj);
    focusByKey(itemKey(obj.kind, obj.name));
    onObjectContextMenu?.(obj, itemRefs[itemKey(obj.kind, obj.name)] ?? null, {
      x: event.clientX,
      y: event.clientY,
    });
  }

  function discardPendingDescriptions(): void {
    for (const name of describing) expanded.delete(name);
    describing.clear();
  }

  export function refreshMetadata(): Promise<void> {
    return loadMetadata(sessionId);
  }

  async function loadMetadata(sid: string): Promise<void> {
    if (sessionClosing || !isCurrentSession(sid)) return;
    // A refresh replaces both earlier discoveries and descriptions of
    // objects from the previous schema snapshot.
    const request = ++generation;
    discardPendingDescriptions();
    loading = true;
    loadError = null;
    try {
      const result = await discover(sid);
      if (!ownsReply(sid, request)) return;
      const focused = visibleItems.find((item) => item.key === focusKey);
      const restoreFocus = focused && document.activeElement === itemRefs[focused.key];
      // Discovery returns names and kinds. Expand again to load fresh columns.
      expanded.clear();
      columnErrors.clear();
      objects = result.objects;
      truncated = result.truncated;
      discovered = true;
      const focus =
        result.objects.find(
          (obj) => itemKey(obj.kind, obj.name) === focusKey || obj.name === focused?.parentName,
        ) ?? result.objects[0];
      const nextFocus = focus ? itemKey(focus.kind, focus.name) : null;
      focusKey = nextFocus;
      if (restoreFocus && nextFocus !== null && nextFocus !== focused.key) {
        // Move off a removed tree item without stealing focus if the user
        // moved to another control while the tree was updating.
        void tick().then(() => {
          if (ownsReply(sid, request) && document.activeElement === document.body) {
            focusByKey(nextFocus);
          }
        });
      }
      onObjectsChange?.(objects);
    } catch (e) {
      if (ownsReply(sid, request)) loadError = toMessage(e);
    } finally {
      if (ownsReply(sid, request)) loading = false;
    }
  }

  $effect.pre(() => {
    const sid = sessionId;
    objects = [];
    loading = false;
    discovered = false;
    loadError = null;
    truncated = false;
    expanded.clear();
    describing.clear();
    columnErrors.clear();
    selected = null;
    focusKey = null;
    untrack(() => void loadMetadata(sid));
    return () => {
      generation++;
    };
  });

  $effect.pre(() => {
    if (sessionClosing) {
      generation++;
      discardPendingDescriptions();
      loading = false;
    }
  });
</script>

<aside class="sidebar">
  <h2 class="title">Schema</h2>

  {#if loadError}
    <p class="error" role="alert">{loadError}</p>
  {/if}
  {#if loading}
    <p class="muted" role="status">{discovered ? "Refreshing schema…" : "Loading…"}</p>
  {/if}
  {#if truncated}
    <p class="limit" role="status">
      Some tables or views are hidden. Schema checks the first 10,000 names and skips empty names
      or names over 256 bytes.
    </p>
  {/if}
  {#if objects.length > 0}
    <ul class="objects" role="tree" aria-label="Database objects" onkeydown={onTreeKeydown}>
      {#each objects as obj (obj.name)}
        {@const objKey = itemKey(obj.kind, obj.name)}
        <li
          role="treeitem"
          aria-expanded={expanded.has(obj.name)}
          aria-selected={selected === obj.name ? "true" : "false"}
          tabindex={focusKey === objKey ? 0 : -1}
          data-context-target="object"
          bind:this={itemRefs[objKey]}
        >
          <!-- svelte-ignore a11y_no_static_element_interactions -->
          <div
            class="row"
            class:selected={selected === obj.name}
            oncontextmenu={(e) => onContextMenu(e, obj)}
          >
            <button
              type="button"
              class="expand"
              aria-label={expanded.has(obj.name) ? "Collapse" : "Expand"}
              aria-expanded={expanded.has(obj.name)}
              disabled={loading || sessionClosing}
              tabindex="-1"
              onclick={() => toggle(obj.name)}
            >
              <svg width="0.8em" height="0.8em" viewBox="0 0 12 12" aria-hidden="true">
                <path fill="currentColor" d={expanded.has(obj.name) ? "M1 3h10L6 10Z" : "M3 1v10l7-5Z"} />
              </svg>
            </button>
            <button type="button" class="name" tabindex="-1" onclick={() => choose(obj)}>
              <span class="kind">{obj.kind}</span>
              <span class="objname">{obj.name}</span>
            </button>
          </div>
          {#if expanded.has(obj.name)}
            {#if obj.column_metadata_truncated}
              <p class="limit" role="status">
                Some columns or types are hidden. Schema checks the first 1,024 columns.
                Empty names and names or types over 256 bytes are skipped.
              </p>
            {/if}
            <ul class="columns" role="group">
              {#if describing.has(obj.name)}
                <li class="muted">Loading columns…</li>
              {:else if columnErrors.has(obj.name)}
                <li>
                  <span class="error" role="alert">
                    {columnErrors.get(obj.name)} Collapse and expand to retry.
                  </span>
                </li>
              {/if}
              {#each obj.columns as col (col.name)}
                {@const colKey = columnKey(obj.name, col.name)}
                <li
                  role="treeitem"
                  aria-selected="false"
                  tabindex={focusKey === colKey ? 0 : -1}
                  bind:this={itemRefs[colKey]}
                >
                  <span class="colname">{col.name}</span>
                  <span class="coltype">{col.type_affinity}</span>
                </li>
              {/each}
            </ul>
          {/if}
        </li>
      {/each}
    </ul>
  {:else if !truncated && !loading && loadError === null}
    <p class="muted">
      {discovered ? "No tables or views found." : "Refresh metadata to load the schema."}
    </p>
  {/if}
</aside>

<style>
  .sidebar {
    font-family: system-ui, sans-serif;
    width: clamp(8rem, 28vw, 18rem);
    min-width: 0;
    overflow-wrap: anywhere;
    height: 100%;
    overflow-y: auto;
    padding: 1rem 0.75rem;
    background: #111827;
    border-right: 1px solid #1f2937;
    color: #e2e8f0;
    box-sizing: border-box;
  }
  @media (max-width: 19rem) {
    .sidebar {
      width: 100%;
    }
  }
  .title {
    font-size: 0.8rem;
    text-transform: uppercase;
    letter-spacing: 0.06em;
    color: #94a3b8;
    margin: 0 0 0.75rem;
  }
  .muted {
    color: #94a3b8;
  }
  .limit {
    color: #fbbf24;
    margin: 0.4rem 0;
    font-size: 0.85rem;
  }
  .error {
    color: #fca5a5;
    word-break: break-word;
  }
  .objects {
    list-style: none;
    margin: 0;
    padding: 0;
  }
  .objects > li {
    margin-bottom: 0.15rem;
  }
  .row {
    display: flex;
    align-items: center;
    gap: 0.25rem;
    border-radius: 0.35rem;
  }
  .row.selected {
    background: #1e293b;
  }
  .objects > li:focus-visible > .row,
  .columns li:focus-visible {
    outline: 2px solid #60a5fa;
    outline-offset: -2px;
  }
  .expand {
    min-width: 24px;
    min-height: 24px;
    background: none;
    border: none;
    color: #94a3b8;
    cursor: pointer;
    width: 1.25rem;
    padding: 0.15rem 0;
    font-size: 0.8rem;
  }
  .name {
    min-width: 0;
    flex-wrap: wrap;
    flex: 1;
    display: flex;
    align-items: baseline;
    gap: 0.4rem;
    background: none;
    border: none;
    color: inherit;
    cursor: pointer;
    text-align: left;
    padding: 0.3rem 0.25rem;
    font: inherit;
  }
  .kind {
    font-size: 0.65rem;
    text-transform: uppercase;
    color: #a5b4c8;
    min-width: 0;
  }
  .objname {
    color: #e2e8f0;
    word-break: break-all;
  }
  .columns {
    list-style: none;
    margin: 0.15rem 0 0.5rem 1.5rem;
    padding: 0;
  }
  .columns li {
    flex-wrap: wrap;
    display: flex;
    justify-content: space-between;
    gap: 0.5rem;
    padding: 0.15rem 0.25rem;
    font-size: 0.8rem;
  }
  .coltype {
    color: #a5b4c8;
    font-variant: small-caps;
  }
</style>
