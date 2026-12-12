// Pure virtualization math for the results grid.
//
// Live grid DOM budget is ≤ 3,000 nodes (performance-budget.md). The grid
// renders a window of rows (and columns when the table is wide) plus a small
// overscan. Indices stay 0-based here; the component maps them to ARIA
// 1-based row/col indexes.

import { renderDbValue, type DbValue } from "./dbvalue";
import { validBinary } from "./value-inspector";

export const ROW_OVERSCAN = 8;
export const COL_OVERSCAN = 4;
export const MAX_DOM_NODES = 3_000;
export const ROW_HEIGHT_PX = 32;
export const COL_WIDTH_PX = 140;
// Include text and Svelte insertion nodes, the grid structure, both
// spacer rows, and up to two spacer cells per header/data row.
const GRID_NODES = 32;
const ROW_NODES = 12;
const CELL_NODES = 2;
/** Grid cell display cap. The full `renderDbValue` string stays on the
 *  `DbValue` for Inspect and copy; only the mounted cell text is shortened. */
export const GRID_DISPLAY_CAP = 160;

/**
 * Shorten an already-rendered cell string to at most 160 Unicode code
 * points plus an ellipsis. Stop scanning as soon as the cap is exceeded.
 */
export function gridDisplayText(rendered: string): string {
  if (rendered.length <= GRID_DISPLAY_CAP) return rendered;
  let codePoints = 0;
  let end = 0;
  for (const point of rendered) {
    if (codePoints === GRID_DISPLAY_CAP) return `${rendered.slice(0, end)}…`;
    end += point.length;
    codePoints++;
  }
  return rendered;
}

export interface VisibleRange {
  start: number;
  end: number;
}

/**
 * The focused results-grid cell as an inspector target: the exact `DbValue`,
 * its column name, and its 0-based row index (`data.inspect_value` displays
 * the row 1-based).
 */
export interface FocusedCell {
  value: DbValue;
  column: string;
  rowIndex: number;
}

/** A changed row shape cannot safely be paired with the original headers.
 *  Keep unavailable cells distinct from SQL NULL on every command surface. */
export function gridCell(row: DbValue[] | undefined, col: number, width: number) {
  if (!Array.isArray(row) || row.length !== width) return null;
  const value = row[col];
  if (!value || typeof value !== "object") return null;
  if (value.kind === "binary" && !validBinary(value.value)) return null;
  if (value.kind === "boolean" && typeof value.value !== "boolean") return null;
  try {
    const display = renderDbValue(value);
    if (typeof display !== "string") return null;
    return { value, preview: gridDisplayText(display) };
  } catch {
    // Missing nested fields must not unmount the rest of the result.
    return null;
  }
}

export function visibleRange(
  offset: number,
  total: number,
  window: number,
  overscan: number,
): VisibleRange {
  if (total <= 0) return { start: 0, end: 0 };
  const start = Math.max(0, Math.min(offset, Math.max(0, total - 1)) - overscan);
  const end = Math.min(total, Math.max(offset, 0) + window + overscan);
  return { start, end: Math.max(start, end) };
}

export function viewportItemCount(viewportSize: number, itemSize: number): number {
  // The leading item can be partially scrolled out of view.
  return Math.ceil(viewportSize / itemSize) + 1;
}

export function gridRowLimit(visibleCols: number): number {
  // Reserve one row for the sticky header.
  return Math.floor((MAX_DOM_NODES - GRID_NODES) / (ROW_NODES + visibleCols * CELL_NODES)) - 1;
}

export function gridColumnLimit(mountedRows: number): number {
  const nodesPerRow = Math.floor((MAX_DOM_NODES - GRID_NODES) / (mountedRows + 1));
  return Math.floor((nodesPerRow - ROW_NODES) / CELL_NODES);
}

export function boundedOverscan(window: number, limit: number, overscan: number): number {
  return Math.max(0, Math.min(overscan, Math.floor((limit - window) / 2)));
}

export function firstVisibleIndex(scrollOffset: number, itemSize: number): number {
  if (itemSize <= 0) return 0;
  return Math.max(0, Math.floor(scrollOffset / itemSize));
}
