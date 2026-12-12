// @vitest-environment happy-dom

import { mount, tick, unmount } from "svelte";
import { fromStore, writable } from "svelte/store";
import { afterEach, expect, it, vi } from "vitest";
import ResultsGrid from "../components/ResultsGrid.svelte";
import type { DbValue } from "./dbvalue";
import { COL_WIDTH_PX, ROW_HEIGHT_PX } from "./results-grid";

function data(height: number, width: number) {
  const columns = Array.from({ length: width }, (_, c) => "column-" + c);
  const rows = Array.from({ length: height }, (_, r) =>
    columns.map((_, c): DbValue => ({ kind: "text", value: r + "-" + c })),
  );
  return { rows, columns };
}

let cleanup: () => void;
afterEach(() => cleanup());

function mountGrid(initial: ReturnType<typeof data>) {
  const result = fromStore(writable(initial));
  const menu = vi.fn();
  const grid = mount(ResultsGrid, {
    target: document.body,
    props: {
      get columns() {
        return result.current.columns;
      },
      get rows() {
        return result.current.rows;
      },
      onCellContextMenu: menu,
    },
  });
  cleanup = () => void unmount(grid);
  return { grid, result, menu };
}

function cell(row: number, col: number) {
  return document.querySelector<HTMLElement>(
    'tr[aria-rowindex="' + (row + 2) + '"] [aria-colindex="' + (col + 1) + '"]',
  )!;
}

function expectStop(target: HTMLElement) {
  const stops = document.querySelectorAll('[tabindex="0"]');
  expect(stops).toHaveLength(1);
  expect(stops[0]).toBe(target);
  expect(document.activeElement).toBe(target);
}

async function key(key: string) {
  document.activeElement!.dispatchEvent(new KeyboardEvent("keydown", { bubbles: true, key }));
  await tick();
}

it("uses the clicked or focused cell for copy, inspect, navigation and context menus", async () => {
  const { grid, menu } = mountGrid(data(4, 4));
  cell(2, 1).click();
  await tick();
  expectStop(cell(2, 1));
  expect(grid.focusedCellValue()).toEqual({ kind: "text", value: "2-1" });
  await key("ArrowRight");
  expectStop(cell(2, 2));
  expect(grid.focusedCellTarget()).toEqual({
    value: { kind: "text", value: "2-2" },
    rowIndex: 2,
    column: "column-2",
  });
  cell(0, 3).dispatchEvent(new MouseEvent("contextmenu", { bubbles: true }));
  await tick();
  expectStop(cell(0, 3));
  expect(menu).toHaveBeenCalledWith(cell(0, 3), { x: 0, y: 0 });
  expect(grid.focusedCellValue()).toEqual({ kind: "text", value: "0-3" });
  cell(-1, 2).dispatchEvent(new MouseEvent("contextmenu", { bubbles: true }));
  await tick();
  expectStop(cell(-1, 2));
  expect(menu).toHaveBeenCalledTimes(1);
  expect(grid.focusedCellTarget()).toBeNull();
  cell(-1, 1).focus();
  await tick();
  expectStop(cell(-1, 1));
  expect(grid.focusedCellTarget()).toBeNull();
  expect(grid.openContextMenuForFocused()).toBe(false);
});

it("keeps a header reachable as virtualization and dataset shrink retire the focused cell", async () => {
  const { grid, result } = mountGrid(data(40, 20));
  cell(0, 0).focus();
  await tick();
  const scroller = document.querySelector<HTMLElement>('[role="grid"]')!.parentElement!;
  scroller.scrollTop = 22 * ROW_HEIGHT_PX;
  scroller.scrollLeft = 12 * COL_WIDTH_PX;
  scroller.dispatchEvent(new Event("scroll"));
  await new Promise<void>((resolve) => requestAnimationFrame(() => resolve()));
  await tick();
  expectStop(cell(-1, 12));
  expect(grid.focusedCellValue()).toBeNull();
  await key("ArrowDown");
  expectStop(cell(22, 12));
  result.current = data(1, 1);
  await tick();
  await tick();
  expectStop(cell(-1, 0));
  expect(grid.focusedCellValue()).toBeNull();
  result.current = data(0, 0);
  await tick();
  await tick();
  expectStop(document.querySelector<HTMLElement>('[role="grid"]')!);
});

it("does not steal focus while retiring an off-grid target", async () => {
  const { grid, result } = mountGrid(data(4, 4));
  cell(3, 3).focus();
  await tick();
  const other = document.body.appendChild(document.createElement("button"));
  try {
    other.focus();
    result.current = data(1, 1);
    await tick();
    await tick();
    expect(document.activeElement).toBe(other);
    expect(cell(-1, 0).tabIndex).toBe(0);
    expect(grid.focusedCellValue()).toBeNull();
  } finally {
    other.remove();
  }
});

it("keeps unavailable cells navigable but never exposes them as values or menu targets", async () => {
  const malformed = data(3, 2);
  malformed.rows[0] = [];
  malformed.rows[1][0] = {
    kind: "binary",
    value: { byte_length: 1, content: { kind: "inline_base64", value: "!!==" } },
  };
  const { grid, menu } = mountGrid(malformed);
  for (const r of [0, 1]) {
    const invalid = cell(r, 0);
    invalid.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true }));
    await tick();
    expectStop(invalid);
    expect(invalid.getAttribute("aria-disabled")).toBe("true");
    expect(invalid.hasAttribute("data-context-target")).toBe(false);
    expect(invalid.textContent).toBe("Unavailable");
    expect(grid.focusedCellValue()).toBeNull();
    expect(grid.focusedCellTarget()).toBeNull();
    expect(grid.openContextMenuForFocused()).toBe(false);
  }
  expect(menu).not.toHaveBeenCalled();
  await key("ArrowRight");
  expectStop(cell(1, 1));
  expect(grid.focusedCellValue()).toEqual({ kind: "text", value: "1-1" });
});
