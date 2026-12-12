import { describe, it, expect } from "vitest";
import type { DbValue } from "./dbvalue";
import { prefillSql, columnNames, quoteSqliteIdent, pullPreview, PREVIEW_ROW_CAP } from "./query";

describe("quoteSqliteIdent", () => {
  it("wraps a plain name in double quotes", () => {
    expect(quoteSqliteIdent("users")).toBe('"users"');
  });

  it("doubles embedded quotes", () => {
    expect(quoteSqliteIdent('a"b')).toBe('"a""b"');
  });
});

describe("prefillSql", () => {
  it("builds a bounded quoted SELECT prefill from the object name", () => {
    expect(prefillSql("users")).toBe('SELECT * FROM "users" LIMIT 100');
  });

  it("quotes names with spaces so the prefill is valid SQL", () => {
    expect(prefillSql("My Table")).toBe('SELECT * FROM "My Table" LIMIT 100');
  });
});

describe("columnNames", () => {
  const rows: DbValue[][] = [
    [
      { kind: "integer", value: { digits: "1", bits: 32, signed: true } },
      { kind: "text", value: "a" },
    ],
  ];

  it("prefers engine-reported result columns", () => {
    expect(columnNames(["x", "y"], rows)).toEqual(["x", "y"]);
  });

  it("does not inherit a selected object's schema when result columns exist", () => {
    expect(columnNames(["one"], rows)).toEqual(["one"]);
  });

  it("falls back to positional names from the first row when no result columns", () => {
    expect(columnNames([], rows)).toEqual(["col_0", "col_1"]);
  });

  it("returns nothing when there is neither schema nor rows", () => {
    expect(columnNames([], [])).toEqual([]);
  });
});

describe("pullPreview", () => {
  it("stops before attaching reordered columns to earlier headers", async () => {
    const rows: DbValue[][] = [[{ kind: "text", value: "A" }, { kind: "text", value: "B" }]];
    const published: DbValue[][][] = [];
    await expect(pullPreview(
      async () => ({ columns: ["x", "y"], rows, truncated: true, next_token: "more" }),
      async () => ({ columns: ["y", "x"], rows, truncated: false, next_token: null }),
      (batch) => published.push(batch.rows),
    )).rejects.toThrow("Preview stopped because the result columns changed. Run again to refresh.");
    expect(published).toEqual([rows]);
  });

  it("appends next batches until not truncated", async () => {
    let calls = 0;
    const result = await pullPreview(
      async () => {
        calls += 1;
        return {
          columns: ["n"],
          rows: [[{ kind: "text", value: "a" }]],
          truncated: true,
          next_token: "more",
        };
      },
      async () => {
        calls += 1;
        return {
          columns: ["n"],
          rows: [[{ kind: "text", value: "b" }]],
          truncated: false,
          next_token: null,
        };
      },
    );
    expect(calls).toBe(2);
    expect(result.rows).toHaveLength(2);
    expect(result.truncated).toBe(false);
  });

  it("reports the first batch before later next() calls resolve", async () => {
    let releaseNext: (() => void) | undefined;
    const nextGate = new Promise<void>((resolve) => {
      releaseNext = resolve;
    });
    const progress: number[] = [];
    const pulling = pullPreview(
      async () => ({
        columns: ["n"],
        rows: [[{ kind: "text", value: "a" }]],
        truncated: true,
        next_token: "more",
      }),
      async () => {
        await nextGate;
        return {
          columns: ["n"],
          rows: [[{ kind: "text", value: "b" }]],
          truncated: false,
          next_token: null,
        };
      },
      (batch) => {
        progress.push(batch.rows.length);
      },
    );
    await Promise.resolve();
    await Promise.resolve();
    expect(progress).toEqual([1]);
    releaseNext!();
    const result = await pulling;
    expect(progress).toEqual([1, 2]);
    expect(result.rows).toHaveLength(2);
  });

  it("stops at the preview row cap", async () => {
    const batch = Array.from({ length: 97 }, () => [{ kind: "text" as const, value: "x" }]);
    let serial = 0;
    const next = async () => ({
      columns: ["n"],
      rows: batch,
      truncated: true,
      next_token: String(++serial),
    });
    const result = await pullPreview(next, next);
    expect(result.rows).toHaveLength(PREVIEW_ROW_CAP);
    expect(result.truncated).toBe(true);
    expect(serial).toBe(11);
  });

  it("keeps a byte-limited preview without requesting another batch", async () => {
    const rows: DbValue[][] = [[{ kind: "text", value: "kept" }]];
    const tokens: string[] = [];
    const result = await pullPreview(
      async () => ({ columns: ["n"], rows, truncated: true, next_token: "one" }),
      async (token) => {
        tokens.push(token);
        if (tokens.length > 1) throw new Error("no remaining batch");
        return { columns: ["n"], rows, truncated: true, next_token: null };
      },
    );
    expect(tokens).toEqual(["one"]);
    expect(result).toEqual({ columns: ["n"], rows: [...rows, ...rows], truncated: true });
  });

  it("stops immediately on a non-progressing reply", async () => {
    const result = await pullPreview(
      async () => ({ columns: ["n"], rows: [], truncated: true, next_token: "unexpected" }),
      async () => {
        throw new Error("empty batches must not be pulled again");
      },
    );
    expect(result.rows).toEqual([]);
    expect(result.truncated).toBe(true);
  });
});
