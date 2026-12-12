import { describe, it, expect, vi } from "vitest";
import type { DbValue } from "./dbvalue";
import { binaryFacts } from "./value-inspector";
import {
  COL_OVERSCAN,
  COL_WIDTH_PX,
  GRID_DISPLAY_CAP,
  ROW_HEIGHT_PX,
  ROW_OVERSCAN,
  boundedOverscan,
  firstVisibleIndex,
  gridCell,
  gridColumnLimit,
  gridDisplayText,
  gridRowLimit,
  viewportItemCount,
  visibleRange,
} from "./results-grid";

describe("gridCell", () => {
  const sqlNull: DbValue = { kind: "null" };
  const binary = (byte_length: number, value: string): DbValue => ({
    kind: "binary",
    value: { byte_length, content: { kind: "inline_base64", value } },
  });

  it("retains the original value alongside a truncated preview", () => {
    const text: DbValue = { kind: "text", value: "😀".repeat(5000) };
    const cell = gridCell([text], 0, 1);
    expect(cell?.value).toBe(text);
    expect(cell?.preview).toBe("😀".repeat(GRID_DISPLAY_CAP) + "…");
  });

  it("distinguishes SQL NULL from missing, mismatched and malformed results", () => {
    expect(gridCell([sqlNull], 0, 1)).toEqual({ value: sqlNull, preview: "NULL" });
    expect(gridCell(undefined, 0, 1)).toBeNull();
    expect(gridCell([sqlNull], 0, 2)).toBeNull();
    expect(gridCell([sqlNull, sqlNull], 0, 1)).toBeNull();
    for (const data of [
      null,
      {},
      { kind: "text" },
      { kind: "integer" },
      { kind: "float", value: {} },
      { kind: "boolean", value: "false" },
    ]) {
      expect(gridCell([data as DbValue], 0, 1)).toBeNull();
    }
  });

  it("accepts empty and padded binary values, rejecting invalid data before decoding", () => {
    expect(binaryFacts(binary(0, ""))?.decodedBytes).toBe(0);
    expect(binaryFacts(binary(1, "AQ=="))?.hex).toBe("01");
    expect(binaryFacts(binary(2, "AQI="))?.hex).toBe("01 02");
    expect(gridCell([binary(3, "AQID")], 0, 1)?.preview).toBe("binary<3B>");
    const decoder = vi.spyOn(globalThis, "atob");
    try {
      for (const data of [
        binary(1, "!!=="),
        binary(1, "AQI="),
        binary(2, "A=AA"),
        binary(-1, ""),
        binary(65538, "AAAA".repeat(21846)),
      ]) {
        expect(gridCell([data], 0, 1)).toBeNull();
        expect(binaryFacts(data)).toBeNull();
      }
      expect(decoder).not.toHaveBeenCalled();
      decoder.mockImplementation(() => {
        throw new Error("decoder failure");
      });
      expect(binaryFacts(binary(1, "AQ=="))).toBeNull();
    } finally {
      decoder.mockRestore();
    }
  });
});

describe("visibleRange", () => {
  it("returns an empty range for no rows", () => {
    expect(visibleRange(0, 0, 40, ROW_OVERSCAN)).toEqual({ start: 0, end: 0 });
  });

  it("clamps to the table and includes overscan", () => {
    expect(visibleRange(0, 200, 40, 8)).toEqual({ start: 0, end: 48 });
    expect(visibleRange(20, 200, 40, 8)).toEqual({ start: 12, end: 68 });
    expect(visibleRange(190, 200, 40, 8)).toEqual({ start: 182, end: 200 });
  });
});

describe("viewport virtualization", () => {
  it("covers the bottom of a tall viewport after scrolling", () => {
    const height = 1713;
    const offset = firstVisibleIndex(335, ROW_HEIGHT_PX);
    const window = viewportItemCount(height, ROW_HEIGHT_PX);
    const range = visibleRange(offset, 240, window, ROW_OVERSCAN);

    expect(range.start).toBeLessThan(offset);
    expect(range.end * ROW_HEIGHT_PX).toBeGreaterThan(335 + height);
    expect(range.end).toBeLessThan(240);
  });

  it("reduces overscan before dropping viewport coverage in a tall, wide result", () => {
    const windowCols = viewportItemCount(1250, COL_WIDTH_PX);
    const windowRows = viewportItemCount(1713, ROW_HEIGHT_PX);
    const rowLimit = gridRowLimit(windowCols);
    const rows = visibleRange(
      10,
      240,
      windowRows,
      boundedOverscan(windowRows, rowLimit, ROW_OVERSCAN),
    );
    const colLimit = gridColumnLimit(rows.end - rows.start);
    const colOverscan = boundedOverscan(windowCols, colLimit, COL_OVERSCAN);
    const cols = visibleRange(10, 90, windowCols, colOverscan);

    expect(colOverscan).toBeLessThan(COL_OVERSCAN);
    expect(cols.start).toBeLessThanOrEqual(10);
    expect(cols.end).toBeGreaterThanOrEqual(10 + windowCols);
    expect(cols.end - cols.start).toBeLessThanOrEqual(colLimit);
    expect(rows.end - rows.start).toBeLessThanOrEqual(gridRowLimit(cols.end - cols.start));
  });
});

describe("gridDisplayText", () => {
  it("leaves short strings unchanged", () => {
    expect(gridDisplayText("hello")).toBe("hello");
    expect(gridDisplayText("x".repeat(GRID_DISPLAY_CAP))).toBe("x".repeat(GRID_DISPLAY_CAP));
  });

  it(`caps longer strings at ${GRID_DISPLAY_CAP} characters plus an ellipsis`, () => {
    const full = "é".repeat(5000);
    const shown = gridDisplayText(full);
    expect(shown).toBe(`${"é".repeat(GRID_DISPLAY_CAP)}…`);
    expect(shown.startsWith(full)).toBe(false);
    expect(shown.length).toBe(GRID_DISPLAY_CAP + 1);
    expect(full.length).toBe(5000);
  });

  it("preserves a supplementary code point at the truncation boundary", () => {
    const prefix = "x".repeat(GRID_DISPLAY_CAP - 1) + "😀";
    expect(gridDisplayText(prefix + "abc")).toBe(prefix + "…");
    expect(gridDisplayText(prefix)).toBe(prefix);
    expect(gridDisplayText("😀".repeat(GRID_DISPLAY_CAP))).toBe("😀".repeat(GRID_DISPLAY_CAP));
  });
});

describe("firstVisibleIndex", () => {
  it("maps scroll offset to a row index", () => {
    expect(firstVisibleIndex(0, 32)).toBe(0);
    expect(firstVisibleIndex(64, 32)).toBe(2);
    expect(firstVisibleIndex(-10, 32)).toBe(0);
  });
});
