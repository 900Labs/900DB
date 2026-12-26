// Renderer → native IPC surface.
//
// Thin typed wrappers over the Tauri 2 custom commands registered in the native
// `#[tauri::command]` surface. The renderer never touches a database driver
// directly: it only invokes these commands, which delegate to the managed app
// core. All command results, metadata, and error strings returned across the
// boundary are treated as untrusted input by the renderer.
//
// Argument naming: Tauri 2 renames snake_case Rust command parameters to
// camelCase on the JS boundary, so `session_id` is passed as `sessionId`. The
// return structs (`SessionInfo`, `ObjectInfo`, ...) are serde-serialized with
// their default (snake_case) field names, so their TS fields stay snake_case.

import { Channel, invoke } from "@tauri-apps/api/core";
import type { DbValue } from "./dbvalue";

export interface SessionInfo {
  session_id: string;
  engine: string;
  read_only: boolean;
}

export interface ColumnInfo {
  name: string;
  type_affinity: string;
}

export interface ObjectInfo {
  name: string;
  kind: string; // "table" | "view"
  columns: ColumnInfo[];
  column_metadata_truncated?: boolean;
}

export interface ExportSummary {
  rows_written: number;
  bytes_written: number;
  format: string;
  truncated: boolean;
}

// SPRINT-024 H2: the export target is chosen ONLY by the user in the native
// save dialog opened inside the command — the renderer never transmits a
// path. A dialog cancel is this distinct non-error outcome, not an error.
// Shape mirrors the Rust enum's serde internal tagging exactly:
// `{"status":"cancelled"}` | `{"status":"completed","summary":{...}}`.
export type ExportOutcome =
  | { status: "cancelled" }
  | { status: "completed"; summary: ExportSummary };

export type ConnectOutcome =
  | { status: "cancelled" }
  | { status: "connected"; session: SessionInfo };

export interface QueryResult {
  columns: string[];
  rows: DbValue[][];
  truncated: boolean;
  // Only a non-null token permits one more pull, even if rows were omitted.
  next_token: string | null;
}

// SPRINT-023b/024: session elevation + typed confirmation bindings. The native
// side owns EVERY safety rule (elevation, byte-equal confirmation,
// classification, typed destructive word, and — SPRINT-024 H4 — the NATIVE
// blocking confirmation dialog the renderer cannot spoof); these wrappers —
// and anything the renderer derives from StatementReview — are convenience
// only and are never trusted by the native gate. The reviewed-flow dialog UI
// is SPRINT-023c.

// The classifier's statement class tag (serde snake_case).
export type StatementClassTag =
  | "read_only"
  | "data_write"
  | "schema_change"
  | "admin"
  | "unknown";

export interface StatementReview {
  class: StatementClassTag;
  // Keyword-table primary verb (canonical uppercase); null for "unknown".
  primary_verb: string | null;
  multi_statement: boolean;
  destructive: boolean;
  review_id: string | null;
}

export interface MutationOutcome {
  rows_affected: number;
}

// SPRINT-026 (M1 packet 9 part 2): local persistence bindings. The store is
// non-secret by construction; all bounds (key/value sizes, draft size,
// history cap, limit clamp) are enforced NATIVELY — these wrappers are thin
// transport only. There is deliberately NO wrapper for appending history:
// history is recorded natively on the execute paths, and the renderer can
// only list and clear it. Restoring a draft never executes anything (that
// UI is part 2b). Results are treated as untrusted input as everywhere else.

// A stored preference as serialized by the native side: a [key, value] pair.
export type Preference = [string, string];

// One executed-statement history row (the user's own SQL plus native
// classifier/outcome tags; local, capped, clearable, never auto-run).
export interface HistoryEntry {
  sql: string;
  kind: string; // "read" | "data_write" | "schema_change"
  outcome: string; // "succeeded" | "failed" | "cancelled"
  executed_at: number;
}

export async function getAllPreferences(): Promise<Preference[]> {
  return invoke<Preference[]>("get_all_preferences");
}

export async function setPreference(key: string, value: string): Promise<void> {
  return invoke("set_preference", { key, value });
}

export async function saveDraft(text: string): Promise<void> {
  return invoke("save_draft", { text });
}

// Only the native shell can start a shutdown. A reply is scoped to its
// pending request. Never send text, paths or a requested action here.
export async function watchDraftShutdown(onRequest: (token: number) => void): Promise<void> {
  const channel = new Channel<number>(onRequest);
  return invoke("watch_draft_shutdown", { channel });
}

export async function resolveDraftShutdown(token: number, allow: boolean): Promise<void> {
  return invoke("resolve_draft_shutdown", { token, allow });
}

export async function loadDraft(): Promise<string | null> {
  return invoke<string | null>("load_draft");
}

// The most recent executed statements, newest first. `limit` is clamped
// natively to 1..=the history cap.
export async function listHistory(limit: number): Promise<HistoryEntry[]> {
  return invoke<HistoryEntry[]>("list_history", { limit });
}

export async function clearHistory(): Promise<void> {
  return invoke("clear_history");
}

export async function connectSqlite(): Promise<ConnectOutcome> {
  return invoke<ConnectOutcome>("connect_sqlite");
}

export interface DiscoverResult {
  objects: ObjectInfo[];
  truncated: boolean;
}

export async function discover(sessionId: string): Promise<DiscoverResult> {
  return invoke<DiscoverResult>("discover", { sessionId });
}

export async function describeObject(sessionId: string, name: string): Promise<ObjectInfo> {
  return invoke<ObjectInfo>("describe_object", { sessionId, name });
}

export async function executeQuery(sessionId: string, sql: string): Promise<QueryResult> {
  return invoke<QueryResult>("execute_query", { sessionId, sql });
}

export async function startQuery(sessionId: string, sql: string, previewId: number): Promise<QueryResult> {
  return invoke<QueryResult>("start_query", { sessionId, sql, previewId });
}

export async function nextBatch(sessionId: string, token: string): Promise<QueryResult> {
  return invoke<QueryResult>("next_batch", { sessionId, token });
}

export interface BrowsePage {
  object_name: string;
  columns: string[];
  rows: DbValue[][];
  page: number;
  page_size: number;
  truncated: boolean;
  paging: string;
  total_known: boolean;
}

export async function browsePage(
  sessionId: string,
  objectName: string,
  filterColumn: string | null,
  filterValue: string | null,
  sortColumn: string | null,
  sortDirection: string | null,
  page: number,
  requestId: number,
): Promise<BrowsePage> {
  return invoke<BrowsePage>("browse_page", {
    sessionId,
    requestId,
    request: {
      object_name: objectName,
      filter_column: filterColumn,
      filter_value: filterValue,
      sort_column: sortColumn,
      sort_direction: sortDirection,
      page,
    },
  });
}

type CancelTarget = { previewId: number; requestId?: never } | { requestId: number; previewId?: never };

export async function cancelOperation(sessionId: string, target: CancelTarget): Promise<void> {
  return target.requestId === undefined
    ? invoke("cancel_operation", { sessionId, previewId: target.previewId })
    : invoke("cancel_operation", { sessionId, requestId: target.requestId });
}

// Export the result of a read-only query. SPRINT-024 H2: there is no path
// parameter — the native side opens the OS save dialog itself, and a user
// cancel resolves to `{ status: "cancelled" }` (never an error). The SQL is
// natively classified: only single-statement read-only queries may export.
export async function exportQuery(
  sessionId: string,
  sql: string,
  format: string,
  requestId: number,
): Promise<ExportOutcome> {
  return invoke<ExportOutcome>("export_query", { sessionId, sql, format, requestId });
}

// Close the native session totally (supervisor close, elevation dies with the
// session, connection dropped). SPRINT-024 H3: UI state must clear only on
// the native success result.
export async function closeSession(sessionId: string): Promise<void> {
  return invoke("close_session", { sessionId });
}

// Open the installed offline help window (or focus the existing one) at the
// index page (`page` omitted/null) or at a specific bundled page. The native
// side validates `page` strictly (relative `help/...html` paths only) and
// blocks every non-app origin; errors are a static redacted message.
export async function openHelp(page?: string): Promise<void> {
  return invoke("help_open", { page: page ?? null });
}

// Classify one statement without executing it or echoing SQL. The native
// review ID binds a write confirmation to this session and exact statement.
// The preview ID lets Cancel identify a read even before its first pull starts.
export async function reviewStatement(
  sessionId: string,
  sql: string,
  previewId: number,
): Promise<StatementReview> {
  return invoke<StatementReview>("review_statement", { sessionId, sql, previewId });
}

// Deliberately leave safe mode for this session (native authority: supervisor
// write-enable + read-write open; rolls back to read-only on any failure).
export async function requestChangeSession(sessionId: string): Promise<SessionInfo> {
  return invoke<SessionInfo>("request_change_session", { sessionId });
}

// Return the session to safe (read-only) mode.
export async function leaveChangeSession(sessionId: string): Promise<SessionInfo> {
  return invoke<SessionInfo>("leave_change_session", { sessionId });
}

// Execute ONE gated mutation. The native gate requires (in order): an
// elevated session, `confirmedSql` byte-equal to `sql`, a single-statement
// data-write/schema-change classification, and — for destructive statements —
// `typedWord` equal to the primary verb (trimmed, case-insensitive).
// Autocommit only; admin verbs and transactions are refused in every mode.
export async function executeMutation(
  sessionId: string,
  sql: string,
  confirmedSql: string,
  typedWord: string | null,
  reviewId: string,
  requestId: number,
): Promise<MutationOutcome> {
  return invoke<MutationOutcome>("execute_mutation", {
    sessionId,
    sql,
    confirmedSql,
    typedWord,
    reviewId,
    requestId,
  });
}
