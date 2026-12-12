<script lang="ts">
  import { tick } from "svelte";
  import type { DbValue } from "../lib/dbvalue";
  import type { FocusedCell } from "../lib/results-grid";
  import {
    COL_OVERSCAN,
    COL_WIDTH_PX,
    ROW_HEIGHT_PX,
    ROW_OVERSCAN,
    boundedOverscan,
    firstVisibleIndex,
    gridColumnLimit,
    gridCell,
    gridRowLimit,
    viewportItemCount,
    visibleRange,
  } from "../lib/results-grid";

  let {
    columns,
    rows,
    ariaLabel = "Results",
    onCellFocusChange,
    onCellContextMenu,
  }: {
    columns: string[];
    rows: DbValue[][];
    ariaLabel?: string;
    onCellFocusChange?: (active: boolean) => void;
    onCellContextMenu?: (
      anchor: HTMLElement | null,
      position: { x: number; y: number } | null,
    ) => void;
  } = $props();

  let scroller = $state<HTMLDivElement | null>(null);
  let scrollTop = $state(0);
  let scrollLeft = $state(0);
  let viewportWidth = $state(COL_WIDTH_PX);
  let viewportHeight = $state(ROW_HEIGHT_PX * 2);
  let measured = $state(false);
  let scrollRaf = 0;
  let focusRow = $state(-1);
  let focusCol = $state(0);
  let target = $derived(gridCell(rows[focusRow], focusCol, columns.length));
  let cellTargetActive = $derived(target !== null);

  $effect(() => {
    onCellFocusChange?.(cellTargetActive);
  });

  let columnWindow = $derived(
    Math.min(columns.length, viewportItemCount(viewportWidth, COL_WIDTH_PX)),
  );
  let maxMountedRows = $derived(gridRowLimit(columnWindow));
  // If the viewport itself would exceed the budget, keep more rows
  // reachable by scrolling instead of showing an unrendered spacer.
  let maxViewportHeight = $derived(
    rows.length > maxMountedRows ? (maxMountedRows - 1) * ROW_HEIGHT_PX : undefined,
  );
  let rowWindow = $derived(
    Math.min(rows.length, maxMountedRows, viewportItemCount(viewportHeight, ROW_HEIGHT_PX)),
  );
  let rowOffset = $derived(firstVisibleIndex(scrollTop, ROW_HEIGHT_PX));
  let rowRange = $derived(
    visibleRange(
      rowOffset,
      rows.length,
      rowWindow,
      boundedOverscan(rowWindow, maxMountedRows, ROW_OVERSCAN),
    ),
  );
  let maxMountedCols = $derived(gridColumnLimit(rowRange.end - rowRange.start));
  let colOffset = $derived(firstVisibleIndex(scrollLeft, COL_WIDTH_PX));
  let colRange = $derived(
    visibleRange(
      colOffset,
      columns.length,
      columnWindow,
      boundedOverscan(columnWindow, maxMountedCols, COL_OVERSCAN),
    ),
  );
  let visibleRows = $derived(rows.slice(rowRange.start, rowRange.end));
  let visibleCols = $derived(columns.slice(colRange.start, colRange.end));

  function cellAt(row: number, col: number): HTMLElement | null {
    return (
      scroller?.querySelector<HTMLElement>(
        `tr[aria-rowindex="${row + 2}"] [aria-colindex="${col + 1}"]`,
      ) ?? null
    );
  }

  function rememberFocus(row: number, col: number): void {
    // A native focus move can scroll an overscan cell into view before the
    // next animation frame. Keep the virtual window on the same coordinates.
    syncScroll();
    focusRow = row;
    focusCol = col;
    onCellFocusChange?.(cellTargetActive);
  }

  function focusPointerTarget(event: MouseEvent): void {
    // Some WebViews do not focus a tabindex=-1 cell on pointer activation.
    const cell =
      event.target instanceof Element ? event.target.closest<HTMLElement>("[aria-colindex]") : null;
    if (cell && document.activeElement !== cell) cell.focus();
  }

  // Browsing by scroll or receiving a shorter dataset can retire a cell
  // independently of keyboard navigation. Leave a visible header tabbable,
  // never a different data value that would silently become a copy target.
  $effect.pre(() => {
    if (!scroller) return;
    const rowGone =
      focusRow >= 0 &&
      (focusRow < rowRange.start ||
        focusRow >= rowRange.end ||
        (measured &&
          (focusRow < rowOffset || (focusRow + 1) * ROW_HEIGHT_PX >= scrollTop + viewportHeight)));
    const colGone =
      focusCol < colRange.start ||
      focusCol >= colRange.end ||
      (measured && (focusCol < colOffset || focusCol * COL_WIDTH_PX >= scrollLeft + viewportWidth));
    if (!rowGone && !colGone) return;

    const previous = document.activeElement;
    const hadFocus = scroller.contains(previous);
    focusRow = -1;
    const header =
      viewportWidth >= 2 * COL_WIDTH_PX ? Math.ceil(scrollLeft / COL_WIDTH_PX) : colOffset;
    focusCol = Math.max(0, Math.min(header, columns.length - 1));
    if (hadFocus) {
      void tick().then(() => {
        if (document.activeElement !== previous && document.activeElement !== document.body) return;
        scroller?.querySelector<HTMLElement>('[tabindex="0"]')?.focus({ preventScroll: true });
      });
    }
  });

  function setViewport(rect: DOMRectReadOnly): void {
    // Keep the last measurement while the workspace tab is hidden.
    if (rect.width === 0 || rect.height === 0) return;
    viewportWidth = rect.width;
    viewportHeight = rect.height;
    measured = true;
  }

  function syncScroll(): void {
    if (!scroller) return;
    scrollTop = scroller.scrollTop;
    scrollLeft = scroller.scrollLeft;
  }

  function onScroll(): void {
    if (scrollRaf !== 0) return;
    scrollRaf = requestAnimationFrame(() => {
      scrollRaf = 0;
      syncScroll();
    });
  }

  $effect(() => {
    return () => {
      if (scrollRaf !== 0) {
        cancelAnimationFrame(scrollRaf);
        scrollRaf = 0;
      }
    };
  });

  function focusCell(row: number, col: number): void {
    if (columns.length === 0) return;
    const clampedCol = Math.max(0, Math.min(col, columns.length - 1));
    const maxRow = rows.length - 1;
    const clampedRow = Math.max(-1, Math.min(row, maxRow));
    focusRow = clampedRow;
    focusCol = clampedCol;
    if (scroller !== null) {
      // Scroll just enough to expose the cell below the sticky header.
      const top = clampedRow * ROW_HEIGHT_PX;
      const left = clampedCol * COL_WIDTH_PX;
      const nextTop =
        clampedRow < 0
          ? scroller.scrollTop
          : Math.min(top, Math.max(scroller.scrollTop, top + 2 * ROW_HEIGHT_PX - viewportHeight));
      const nextLeft = Math.min(
        left,
        Math.max(scroller.scrollLeft, left + COL_WIDTH_PX - viewportWidth),
      );
      // After a hidden tab reopens, WKWebView can ignore scrollTo({ top: 0, left: 0 }).
      // Set both offsets directly before measuring which cells to mount.
      scroller.scrollTop = nextTop;
      scroller.scrollLeft = nextLeft;
      syncScroll();
    }
    const cell = cellAt(clampedRow, clampedCol);
    // Let focus also reveal the cell in the surrounding workspace pane.
    if (cell) {
      cell.focus();
      return;
    }
    void tick().then(() => {
      if (focusRow === clampedRow && focusCol === clampedCol) {
        cellAt(clampedRow, clampedCol)?.focus();
      }
    });
  }

  function onGridKeydown(event: KeyboardEvent): void {
    if (columns.length === 0) return;
    const maxRow = rows.length - 1;
    const maxCol = columns.length - 1;
    const pageRows = Math.max(1, Math.floor(viewportHeight / ROW_HEIGHT_PX) - 1);
    const rowBeforeNext = focusRow < 0 ? Math.ceil(scrollTop / ROW_HEIGHT_PX) - 1 : focusRow;
    switch (event.key) {
      case "ArrowRight":
        event.preventDefault();
        focusCell(focusRow, focusCol + 1);
        break;
      case "ArrowLeft":
        event.preventDefault();
        focusCell(focusRow, focusCol - 1);
        break;
      case "ArrowDown":
        event.preventDefault();
        focusCell(rowBeforeNext + 1, focusCol);
        break;
      case "ArrowUp":
        event.preventDefault();
        focusCell(focusRow - 1, focusCol);
        break;
      case "PageDown":
        event.preventDefault();
        focusCell(rowBeforeNext + pageRows, focusCol);
        break;
      case "PageUp":
        event.preventDefault();
        focusCell(focusRow - pageRows, focusCol);
        break;
      case "Home":
        event.preventDefault();
        if (event.ctrlKey || event.metaKey) focusCell(0, 0);
        else focusCell(focusRow, 0);
        break;
      case "End":
        event.preventDefault();
        if (event.ctrlKey || event.metaKey) focusCell(maxRow, maxCol);
        else focusCell(focusRow, maxCol);
        break;
      case "F10":
      case "ContextMenu": {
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

  function onCellMenu(event: MouseEvent, r: number, c: number): void {
    event.preventDefault();
    focusCell(r, c);
    if (!cellTargetActive) return;
    onCellContextMenu?.(cellAt(r, c), {
      x: event.clientX,
      y: event.clientY,
    });
  }

  export function openContextMenuForFocused(): boolean {
    if (!cellTargetActive) return false;
    focusCell(focusRow, focusCol);
    onCellContextMenu?.(cellAt(focusRow, focusCol), null);
    return true;
  }

  // The focused cell's exact DbValue (the display/raw/typed copy forms all
  // derive from it).
  export function focusedCellValue(): DbValue | null {
    return target?.value ?? null;
  }

  // SPRINT-030: the focused cell as a value-inspector target (additive
  // sibling of `focusedCellValue` — existing callers are unchanged).
  export function focusedCellTarget(): FocusedCell | null {
    if (!target) return null;
    const column = columns[focusCol];
    return { value: target.value, column, rowIndex: focusRow };
  }
</script>

<div
  class="scroller"
  bind:this={scroller}
  bind:contentRect={null, setViewport}
  onscroll={onScroll}
  style:max-height={maxViewportHeight === undefined ? undefined : `${maxViewportHeight}px`}
>
  <table
    role="grid"
    aria-label="{ariaLabel}, {rows.length} rows"
    aria-rowcount={rows.length + 1}
    aria-colcount={columns.length || undefined}
    tabindex={columns.length === 0 ? 0 : undefined}
    onkeydown={onGridKeydown}
    onclick={focusPointerTarget}
    style:width="{Math.max(columns.length, 1) * COL_WIDTH_PX}px"
  >
    <caption class="sr-only">{ariaLabel}: {rows.length} rows by {columns.length} columns.</caption>
    <!-- svelte-ignore a11y_no_redundant_roles -->
    <thead role="rowgroup">
      <!-- svelte-ignore a11y_no_redundant_roles -->
      <tr role="row" aria-rowindex="1" style:height="{ROW_HEIGHT_PX}px">
        {#if colRange.start > 0}
          <th class="pad" style:width="{colRange.start * COL_WIDTH_PX}px" aria-hidden="true"></th>
        {/if}
        {#each visibleCols as h, i (colRange.start + i)}
          {@const col = colRange.start + i}
          <th
            role="columnheader"
            aria-sort="none"
            aria-colindex={col + 1}
            tabindex={focusRow === -1 && focusCol === col ? 0 : -1}
            onfocus={() => rememberFocus(-1, col)}
            oncontextmenu={focusPointerTarget}
            style:width="{COL_WIDTH_PX}px">{h}</th
          >
        {/each}
        {#if colRange.end < columns.length}
          <th
            class="pad"
            style:width="{(columns.length - colRange.end) * COL_WIDTH_PX}px"
            aria-hidden="true"
          ></th>
        {/if}
      </tr>
    </thead>
    <!-- svelte-ignore a11y_no_redundant_roles -->
    <tbody role="rowgroup">
      {#if rowRange.start > 0}
        <tr class="pad-row" aria-hidden="true">
          <td style:height="{rowRange.start * ROW_HEIGHT_PX}px"></td>
        </tr>
      {/if}
      {#each visibleRows as row, i (rowRange.start + i)}
        {@const r = rowRange.start + i}
        <!-- svelte-ignore a11y_no_redundant_roles -->
        <tr role="row" aria-rowindex={r + 2} style:height="{ROW_HEIGHT_PX}px">
          {#if colRange.start > 0}
            <td class="pad" aria-hidden="true"></td>
          {/if}
          {#each visibleCols as _h, ci (colRange.start + ci)}
            {@const c = colRange.start + ci}
            {@const cell = gridCell(row, c, columns.length)}
            <td
              role="gridcell"
              aria-colindex={c + 1}
              tabindex={focusRow === r && focusCol === c ? 0 : -1}
              data-context-target={cell ? "cell" : undefined}
              aria-disabled={cell ? undefined : true}
              onfocus={() => rememberFocus(r, c)}
              oncontextmenu={(e) => onCellMenu(e, r, c)}>{cell?.preview ?? "Unavailable"}</td
            >
          {/each}
          {#if colRange.end < columns.length}
            <td class="pad" aria-hidden="true"></td>
          {/if}
        </tr>
      {/each}
      {#if rowRange.end < rows.length}
        <tr class="pad-row" aria-hidden="true">
          <td style:height="{(rows.length - rowRange.end) * ROW_HEIGHT_PX}px"></td>
        </tr>
      {/if}
    </tbody>
  </table>
</div>

<style>
  .scroller {
    overflow: auto;
    overflow-anchor: none;
    flex: 1 1 auto;
    min-height: 8rem;
    contain: size;
    border: 0;
  }
  table {
    border-collapse: collapse;
    font-size: 0.85rem;
    table-layout: fixed;
  }
  th,
  td {
    padding: 0 0.6rem;
    /* Keep doubled text and the border inside the virtual 32px row. */
    line-height: 1.1;
    text-align: left;
    border-bottom: 1px solid #1f2937;
    border-right: 1px solid #1f2937;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    box-sizing: border-box;
  }
  th {
    position: sticky;
    top: 0;
    background: #1e293b;
    color: #cbd5e1;
    font-weight: 600;
    z-index: 1;
  }
  tbody tr:nth-child(even) {
    background: #111827;
  }
  th:focus,
  td:focus,
  [role="gridcell"]:focus,
  [role="columnheader"]:focus {
    outline: 2px solid #60a5fa;
    outline-offset: -2px;
  }
  .pad,
  .pad-row td {
    border: 0;
    padding: 0;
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
</style>
