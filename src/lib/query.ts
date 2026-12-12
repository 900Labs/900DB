// Pure, side-effect-free helpers for the query panel.
//
// Kept out of the component so the small pieces of logic that shape editor
// prefill text and result-table headers are unit-testable without mounting
// Svelte. All inputs are treated as untrusted backend/text data.

import type { DbValue } from "./dbvalue";
import type { QueryResult } from "./ipc";

/** Quote one SQLite identifier segment (same rule as the native adapter). */
export function quoteSqliteIdent(ident: string): string {
  return `"${ident.replace(/"/g, '""')}"`;
}

export function prefillSql(objectName: string): string {
  return `SELECT * FROM ${quoteSqliteIdent(objectName)} LIMIT 100`;
}

/** The native core also enforces a cumulative byte budget. */
export const PREVIEW_ROW_CAP = 1_000;

type Preview = Omit<QueryResult, "next_token">;

/** Publish bounded snapshots, pulling only while this Run owns a continuation. */
export async function pullPreview(
  start: () => Promise<QueryResult>,
  next: (token: string) => Promise<QueryResult>,
  onProgress?: (preview: Preview) => void,
  isCurrent: () => boolean = () => true,
): Promise<Preview> {
  const rows: DbValue[][] = [];
  let batch = await start();
  const columns = batch.columns;
  let truncated = false;
  while (isCurrent()) {
    if (!Array.isArray(batch.rows) || !Array.isArray(batch.columns) ||
        batch.columns.some((column) => typeof column !== "string")) {
      throw new Error("Invalid query result.");
    }
    // A continuation can re-execute the SQL after an external schema change.
    // Empty terminal batches carry no values and may omit the original names.
    if (batch.rows.length && (batch.columns.length !== columns.length ||
        batch.columns.some((name, i) => name !== columns[i]))) {
      throw new Error("Preview stopped because the result columns changed. Run again to refresh.");
    }
    const room = PREVIEW_ROW_CAP - rows.length;
    rows.push(...batch.rows.slice(0, room));
    truncated = batch.truncated || batch.rows.length > room;
    onProgress?.({ columns, rows: rows.slice(), truncated });
    const token = batch.next_token;
    if (
      !truncated ||
      !token ||
      !batch.rows.length ||
      rows.length >= PREVIEW_ROW_CAP ||
      !isCurrent()
    ) {
      break;
    }
    batch = await next(token);
  }
  return { columns, rows, truncated };
}

/** Use the engine's result columns, never the selected object's schema. */
export function columnNames(resultColumns: string[], rows: DbValue[][]): string[] {
  if (resultColumns.length > 0) {
    return resultColumns;
  }
  const first = rows.find(Array.isArray);
  return first?.map((_, i) => `col_${i}`) ?? [];
}
