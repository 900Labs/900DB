//! Tauri 2 IPC command surface: thin `#[tauri::command]` wrappers over the
//! testable [`crate::app::Db900App`] core.
//!
//! Commands delegate to the managed [`Db900App`] state. The command layer
//! takes renderer-supplied arguments, calls the corresponding app-core method, and
//! maps [`AppError`] into a serializable `String` (Tauri requires command error
//! types to implement `serde::Serialize`). All read-only enforcement, limit
//! bounds, type fidelity, and redaction happen in the app core + adapter —
//! never here.
//!
//! ## Custom commands and the capability permission system
//!
//! Since SPRINT-024 (H1) the app defines its ACL manifest (`build.rs` lists
//! every command via `tauri_build::AppManifest::commands`), so the Tauri 2
//! runtime gates EVERY custom command through the capability permission
//! allowlist (`capabilities/default.json`, targeting `windows: ["main"]`
//! only): a command is invokable only from the `main` window and only when
//! its generated `allow-<command>` permission is granted. The help window
//! holds ZERO capabilities AND no command grants — it cannot invoke
//! anything. The boundary proof in `tests/boundary.rs` pins the capability
//! windows/permission list, the registered command inventory, and the
//! post-build ACL state in `gen/schemas`.
//!
//! ## Installed help window (SPRINT-020 / M1-13)
//!
//! `help_open` focuses the single existing `help` window or creates it once
//! with a navigation guard locked to app-local origins. The window is created
//! at runtime and holds ZERO capabilities AND no command grants
//! (`capabilities/default.json` targets `windows: ["main"]` only — asserted
//! by a boundary drift test). Its content is the embedded offline
//! documentation package (`public/help/` → `dist/help/`, built by
//! `make help-embed` and proven remote-free by the M0-14 verifier).
//!
//! As of SPRINT-021 the command takes an optional validated `page` parameter:
//! `None` opens `help/index.html`; `Some(page)` must pass the pure
//! [`help_page_url`] validator (relative `help/<page>.html` paths only — no
//! traversal, no absolute paths, no query/fragment/encoded tricks) or the
//! command fails with the static redacted message WITHOUT creating a window.
//! When the window already exists, a validated page NAVIGATES it to the topic
//! (via [`help_navigate_url`], predicate-checked) and then focuses it; a
//! plain open keeps focus-only semantics. The navigation guard stays applied
//! to whatever URL is ultimately loaded.
//!
//! ## Session elevation + typed confirmation (SPRINT-023b / DEC-0003 M1 gate)
//!
//! `request_change_session` / `leave_change_session` / `review_statement` /
//! `execute_mutation` expose the NATIVE write gate. The split of
//! responsibilities is strict:
//!
//! - **Native authority**: every safety rule — supervisor write-enablement
//!   (now enforced on the LIVE operation path, M3), byte-equal statement
//!   confirmation, single-statement DataWrite/SchemaChange classification,
//!   the typed primary-verb word for destructive statements,
//!   unbound-parameter refusal, the bounded-input ceiling, and — since
//!   SPRINT-024 (H4) — the NATIVE blocking confirmation dialog (the
//!   unspoofable human factor; the only place statement text is displayed) —
//!   is enforced in `Db900App` + the SQLite adapter. The renderer (including
//!   anything it derives from `review_statement`) is CONVENIENCE ONLY and is
//!   never trusted; calling `execute_mutation` without a real elevation, a
//!   byte-equal confirmation, or a NATIVE dialog approval is refused no
//!   matter what the renderer believes.
//! - **Autocommit only**: each mutation runs as ONE autocommit statement.
//!   Explicit transactions (`BEGIN`/`COMMIT`/`SAVEPOINT`/...) and admin verbs
//!   (`PRAGMA`, `ATTACH`, `VACUUM`, ...) classify as Admin and are refused in
//!   EVERY mode, elevated or not.
//! - **Elevation is session-scoped**: it swaps the session's connection to a
//!   read-write open (no create-on-typo; file permissions are the authority)
//!   and NEVER persists — every fresh `connect_sqlite` starts read-only, and
//!   `leave_change_session` swaps back to a fresh read-only connection.
//! - **Redaction**: refusal messages are distinct, actionable, and redacted;
//!   user statement text is never echoed into an error (`StatementReview`
//!   carries classification and a session-bound ID for a reviewable write).
//!
//! ## Local persistence (SPRINT-026 / M1 packet 9 part 2)
//!
//! `get_all_preferences` / `set_preference` / `save_draft` / `load_draft` /
//! `list_history` / `clear_history` expose the NON-SECRET local metadata
//! store (all bounds enforced natively in the `db900db-meta` crate). There
//! is deliberately NO `append_history` command: executed-statement history
//! is recorded NATIVELY on the execute paths only, and restoring a draft
//! never executes anything. When the store failed to open at startup, every
//! command returns the distinct honest "local state unavailable" refusal.
//!
//! Query preview pulls, Browse pages and exports reserve a native worker
//! and an interactive lane before dispatch. The WebView can deliver
//! [`cancel_operation`] while work is queued or running. Writes remain synchronous.

use tauri::{AppHandle, State};

use crate::app::{
    AppError, BrowsePage, BrowsePageRequest, ConnectOutcome, Db900App, DiscoverResult,
    ExportFormat, ExportOutcome, HistoryRecord, MutationOutcome, ObjectInfo, QueryResult,
    SessionInfo, StatementReview,
};

/// Open a SQLite database read-only and register a session for it.
///
/// The target is chosen ONLY by the user in the native open dialog opened
/// inside the command. There is no path parameter. A dialog cancel is the
/// honest non-error [`ConnectOutcome::Cancelled`].
#[tauri::command]
pub fn connect_sqlite(app: State<'_, Db900App>) -> Result<ConnectOutcome, String> {
    app.connect_sqlite_from_dialog()
        .map_err(app_error_to_string)
}

/// Enumerate the tables/views of a connected session (names and kinds only).
///
/// Delegates to [`Db900App::discover`]. Columns load via [`describe_object`].
#[tauri::command]
pub fn discover(app: State<'_, Db900App>, session_id: String) -> Result<DiscoverResult, String> {
    app.with_synchronous_connection(&session_id, || app.discover(&session_id))
        .map_err(app_error_to_string)
}

/// Load columns for one object (lazy tree expand).
#[tauri::command]
pub fn describe_object(
    app: State<'_, Db900App>,
    session_id: String,
    name: String,
) -> Result<ObjectInfo, String> {
    app.with_synchronous_connection(&session_id, || app.describe_object(&session_id, &name))
        .map_err(app_error_to_string)
}

/// Execute one bounded read query and return its typed rows.
///
/// Delegates to [`Db900App::execute_query`]. Write/DDL/unknown statements are
/// refused because the session is read-only; the adapter enforces M0-04 limits.
#[tauri::command]
pub fn execute_query(
    app: State<'_, Db900App>,
    session_id: String,
    sql: String,
) -> Result<QueryResult, String> {
    app.execute_query(&session_id, &sql)
        .map_err(app_error_to_string)
}

/// Start a preview pull (first bounded batch). Further rows via [`next_batch`].
#[tauri::command]
pub async fn start_query(
    handle: AppHandle,
    app: State<'_, Db900App>,
    session_id: String,
    sql: String,
    preview_id: Option<u64>,
) -> Result<QueryResult, String> {
    let preview = app
        .prepare_start_preview(&session_id, sql, preview_id)
        .map_err(app_error_to_string)?;
    run_on_worker(handle, preview, Db900App::run_preview).await
}

/// Next preview batch for the single-use token returned by the prior batch.
#[tauri::command]
pub async fn next_batch(
    handle: AppHandle,
    app: State<'_, Db900App>,
    session_id: String,
    token: String,
) -> Result<QueryResult, String> {
    let preview = app
        .prepare_next_batch(&session_id, &token)
        .map_err(app_error_to_string)?;
    run_on_worker(handle, preview, Db900App::run_preview).await
}

/// The prepared work owns its registration and worker slot. Move both
/// into the blocking job so they survive a dropped IPC response future.
async fn run_on_worker<P: Send + 'static, T: Send + 'static>(
    handle: AppHandle,
    prepared: P,
    run: fn(&Db900App, P) -> Result<T, AppError>,
) -> Result<T, String> {
    use tauri::Manager;

    tauri::async_runtime::spawn_blocking(move || run(&handle.state::<Db900App>(), prepared))
        .await
        .map_err(|_| "operation worker stopped; check the result before trying again".to_owned())?
        .map_err(app_error_to_string)
}

/// One generated 100-row browse page (quoted identifiers, bound filter).
#[tauri::command]
pub async fn browse_page(
    handle: AppHandle,
    app: State<'_, Db900App>,
    session_id: String,
    request: BrowsePageRequest,
    request_id: u64,
) -> Result<BrowsePage, String> {
    let browse = app
        .prepare_browse_page(&session_id, request, request_id)
        .map_err(app_error_to_string)?;
    run_on_worker(handle, browse, Db900App::run_browse_page).await
}

/// Cancel exactly one named Query preview or workbench request.
#[tauri::command]
pub fn cancel_operation(
    app: State<'_, Db900App>,
    session_id: String,
    preview_id: Option<u64>,
    request_id: Option<u64>,
) -> Result<(), String> {
    match (preview_id, request_id) {
        (Some(id), None) => app.cancel_matching(&session_id, Some(id)),
        (None, Some(id)) => app.cancel_request(&session_id, id),
        _ => return Err("Cancel requires exactly one preview ID or request ID".into()),
    }
    .map_err(app_error_to_string)
}

/// Close a connected session NATIVELY and totally (SPRINT-024 H3).
///
/// Delegates to [`Db900App::close_session`]: supervisor close transition,
/// elevation disabled (dies with the session), any running statement
/// interrupted, and the connection dropped from the session table. The
/// renderer clears its UI state ONLY on the native success result.
#[tauri::command]
pub fn close_session(app: State<'_, Db900App>, session_id: String) -> Result<(), String> {
    app.close_session(&session_id).map_err(app_error_to_string)
}

/// Export the result of a read-only SELECT to a file (CSV safe-default or
/// NDJSON) — SPRINT-024 H2: the target path is chosen ONLY by the user in the
/// NATIVE save dialog opened inside the command. The renderer never
/// transmits a filesystem path (there is no path parameter at all); a user
/// cancel of the dialog is the honest non-error
/// [`ExportOutcome::Cancelled`] and writes NOTHING. The SQL is natively
/// classified first (M5): only a single-statement read-only query may be
/// exported, on any session mode. The rows stream one at a time through the
/// export writer. Only a completed temporary file replaces the destination.
#[tauri::command]
pub async fn export_query(
    handle: AppHandle,
    app: State<'_, Db900App>,
    session_id: String,
    sql: String,
    format: ExportFormat,
    request_id: u64,
) -> Result<ExportOutcome, String> {
    let export = app
        .prepare_export_query(&session_id, sql, format, request_id)
        .map_err(app_error_to_string)?;
    run_on_worker(handle, export, Db900App::run_export_query).await
}

/// The label of the (single, bounded) installed-help window. Repeat
/// invocations of [`help_open`] focus the existing window instead of creating
/// another one.
pub const HELP_WINDOW_LABEL: &str = "help";

/// The help window title (exposed to the OS window list and accessibility
/// APIs).
const HELP_WINDOW_TITLE: &str = "900DB Help";

/// The app-relative entry URL of the embedded offline documentation package
/// (bundled from `public/help/` by the renderer build; `WebviewUrl::App`
/// resolves it against the packaged assets / dev origin).
pub(crate) const HELP_ENTRY_URL: &str = "help/index.html";

/// Inner size of the help window (the M1 constrained-layout qualification
/// size, matching the main window).
const HELP_WINDOW_WIDTH: f64 = 1024.0;
const HELP_WINDOW_HEIGHT: f64 = 700.0;

/// The app-local origins the help webview may ever navigate to: the packaged
/// forms (`tauri://localhost` on Linux/Windows, `https://tauri.localhost` on
/// Windows, `http://tauri.localhost` on macOS) and the Vite dev origin
/// (dev builds only — see [`help_allows_url_profile`]). Everything else —
/// external https/http/ws, `data:`, `blob:`, scheme-relative, or any other
/// origin — is blocked (the offline package is self-contained; external
/// links simply do not navigate).
pub(crate) const HELP_ALLOWED_ORIGINS: &[&str] = &[
    "tauri://localhost",
    "https://tauri.localhost",
    "http://tauri.localhost",
    "http://localhost:1420",
];

/// The Vite dev origin (allowed only in debug builds).
pub(crate) const HELP_DEV_ORIGIN: &str = "http://localhost:1420";

/// Limit the help window to the bundled help path on an exact local origin.
/// The slash before the path excludes lookalike hosts, ports and userinfo.
/// Only debug builds may load the development origin.
pub(crate) fn help_allows_url(url: &str) -> bool {
    help_allows_url_profile(url, cfg!(debug_assertions))
}

/// The profile-pure core of [`help_allows_url`]: `allow_dev_origin` stands in
/// for the build profile so the RELEASE behavior (`false`) is unit-testable
/// from a debug test build.
pub(crate) fn help_allows_url_profile(url: &str, allow_dev_origin: bool) -> bool {
    let normalized = url.trim().to_ascii_lowercase();
    HELP_ALLOWED_ORIGINS.iter().any(|origin| {
        if *origin == HELP_DEV_ORIGIN && !allow_dev_origin {
            return false;
        }
        match normalized.strip_prefix(origin) {
            Some(rest) => is_navigable_help_path(rest),
            None => false,
        }
    })
}

/// Bundled pages link to section IDs such as `#filter-rows`. Check the
/// fragment separately so it cannot change the path or origin checks.
/// The renderer-facing `help_page_url` still takes a plain HTML path.
fn is_navigable_help_path(rest: &str) -> bool {
    let path = match rest.split_once('#') {
        Some((path, section)) => {
            if section.is_empty()
                || !section
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            {
                return false;
            }
            path
        }
        None => rest,
    };
    (path == "/help" || path.starts_with("/help/"))
        && !path.contains("..")
        && !path.contains(['%', '\\', '?'])
}

/// The static, redacted error message [`help_open`] returns on failure. It is
/// deliberately constant: no OS error text, paths, or any dynamic detail ever
/// crosses the boundary to the renderer.
pub(crate) const HELP_OPEN_ERROR: &str = "Local help could not be opened.";

/// Map ANY underlying open-or-focus failure onto the static
/// [`HELP_OPEN_ERROR`] message. The source error is intentionally discarded
/// (redaction by construction, not by scrubbing).
pub(crate) fn redacted_help_error<E: std::fmt::Display>(_e: E) -> String {
    HELP_OPEN_ERROR.to_string()
}

/// Pure validator for the optional `page` argument of [`help_open`]
/// (SPRINT-021). Accepts ONLY relative paths shaped
/// `help/[A-Za-z0-9_/.-]+\.html`: the `help/` prefix, at least one further
/// character before a final `.html`, no `..` anywhere, no leading `/`, and no
/// character outside the allowlist (so `%2e`-encoding, backslashes, query or
/// fragment separators, and whitespace all fail closed). Returns the validated
/// `help/…` URL for [`tauri::WebviewUrl::App`], or `None` for anything else.
pub(crate) fn help_page_url(page: &str) -> Option<String> {
    if page.contains("..") {
        return None;
    }
    let rest = page.strip_prefix("help/")?;
    let stem = rest.strip_suffix(".html")?;
    if stem.is_empty() {
        return None;
    }
    let allowed = |c: char| matches!(c, 'a'..='z' | 'A'..='Z' | '0'..='9' | '_' | '/' | '.' | '-');
    if !stem.chars().all(allowed) {
        return None;
    }
    Some(page.to_string())
}

/// Pure helper for the already-open-window path of [`help_open`] (SPRINT-021
/// remediation F-1): combine the EXISTING help window's current URL origin
/// with a page path, returning `Some(origin/page)` only when the page itself
/// passes [`help_page_url`] AND the combined URL passes [`help_allows_url`].
/// Anything else yields `None`, which the caller maps to the static redacted
/// error instead of navigating anywhere (fail-closed).
pub(crate) fn help_navigate_url(current_origin: &str, page: &str) -> Option<String> {
    let validated = help_page_url(page)?;
    let origin = current_origin.trim().trim_end_matches('/');
    if origin.is_empty() {
        return None;
    }
    let combined = format!("{origin}/{validated}");
    if help_allows_url(&combined) {
        Some(combined)
    } else {
        None
    }
}

/// Origin prefix (scheme + authority, path excluded) of a URL string, used to
/// assemble the navigation URL for an already-open help window.
/// `Url::origin()` serializes non-special schemes such as `tauri://` as
/// `"null"` (opaque origin), so the prefix is taken positionally instead; the
/// combined URL is re-checked by [`help_allows_url`] afterwards, so a
/// malformed input can never navigate anywhere unexpected (fail-closed).
pub(crate) fn origin_prefix(url: &str) -> &str {
    let s = url.trim();
    let start = s.find("://").map_or(0, |i| i + 3);
    match s[start..].find('/') {
        Some(end) => &s[..start + end],
        None => s,
    }
}

/// Open the installed offline help in a separate native window, or navigate +
/// focus the existing one (single window, bounded). `page: None` loads the
/// bundled `help/index.html` (focus-only when the window already exists);
/// `Some(page)` must pass [`help_page_url`] or the command fails with the
/// static redacted message before any window is touched — and when the window
/// already exists, the validated page navigates it via [`help_navigate_url`]
/// before focusing. The navigation guard blocks every non-app-local origin
/// (and, since SPRINT-024 M2, confines navigation to the help
/// package), and the window holds ZERO capabilities AND no command
/// grants (the capability file targets `main` only). Failures map to a
/// static redacted message.
#[tauri::command]
pub fn help_open(app: tauri::AppHandle, page: Option<String>) -> Result<(), String> {
    let validated = match page.as_deref() {
        None => None,
        Some(p) => match help_page_url(p) {
            Some(v) => Some(v),
            None => return Err(HELP_OPEN_ERROR.to_string()),
        },
    };
    open_or_focus_help_window(&app, validated.as_deref())
}

/// Focus the existing help window — navigating it to a validated page first
/// when one was requested — or create it once with the navigation guard.
/// Creation is kept thin (no options beyond title/size/resizability +
/// navigation guard) so the boundary stays auditable.
fn open_or_focus_help_window(app: &tauri::AppHandle, page: Option<&str>) -> Result<(), String> {
    use tauri::Manager;

    if let Some(existing) = app.get_webview_window(HELP_WINDOW_LABEL) {
        if let Some(validated) = page {
            let current = existing.url().map_err(redacted_help_error)?;
            let nav = help_navigate_url(origin_prefix(current.as_str()), validated)
                .ok_or_else(|| HELP_OPEN_ERROR.to_string())?;
            let parsed = tauri::Url::parse(&nav).map_err(redacted_help_error)?;
            existing.navigate(parsed).map_err(redacted_help_error)?;
        }
        return existing.set_focus().map_err(redacted_help_error);
    }
    let url = page.unwrap_or(HELP_ENTRY_URL);
    tauri::WebviewWindowBuilder::new(app, HELP_WINDOW_LABEL, tauri::WebviewUrl::App(url.into()))
        .title(HELP_WINDOW_TITLE)
        .inner_size(HELP_WINDOW_WIDTH, HELP_WINDOW_HEIGHT)
        .resizable(true)
        .on_navigation(|url| help_allows_url(url.as_str()))
        .build()
        .map_err(redacted_help_error)?;
    Ok(())
}

/// Classify one statement. A write also receives a single-use native review
/// ID bound to its exact SQL and session. Reviewing executes no SQL.
#[tauri::command]
pub fn review_statement(
    app: State<'_, Db900App>,
    session_id: String,
    sql: String,
    preview_id: Option<u64>,
) -> Result<StatementReview, String> {
    match preview_id {
        Some(id) => app.review_statement_with_preview(&session_id, &sql, Some(id)),
        None => app.review_statement(&session_id, &sql),
    }
    .map_err(app_error_to_string)
}

/// Deliberately leave safe mode for a session (DEC-0003 elevation).
///
/// Delegates to [`Db900App::request_change_session`]: supervisor
/// `enable_write` -> read-write open (no CREATE; file permissions are the
/// authority) -> in-place connection swap. On ANY failure the session rolls
/// back to read-only mode with a read-only connection and a redacted error.
/// Elevation is session-scoped and never persists across a new connection.
#[tauri::command]
pub fn request_change_session(
    app: State<'_, Db900App>,
    session_id: String,
) -> Result<SessionInfo, String> {
    app.with_synchronous_connection(&session_id, || app.request_change_session(&session_id))
        .map_err(app_error_to_string)
}

/// Return a session to safe (read-only) mode.
///
/// Delegates to [`Db900App::leave_change_session`]: supervisor
/// `disable_write` plus a FRESH read-only connection swapped in place.
#[tauri::command]
pub fn leave_change_session(
    app: State<'_, Db900App>,
    session_id: String,
) -> Result<SessionInfo, String> {
    app.with_synchronous_connection(&session_id, || app.leave_change_session(&session_id))
        .map_err(app_error_to_string)
}

/// Execute ONE gated mutation on an elevated session (DEC-0003 M1 gate).
///
/// Delegates to [`Db900App::execute_mutation_for_request`]. ALL rules are enforced
/// natively, in order: session exists; supervisor write-enabled;
/// `confirmed_sql` byte-equal to `sql`; single-statement DataWrite/
/// SchemaChange classification with a keyword-table primary verb; destructive
/// statements additionally require `typed_word` to equal the primary verb
/// (trimmed, case-insensitive); then the adapter runs it in autocommit mode
/// and returns the changed-row count. Admin verbs, transactions, reads, and
/// multi-statement/unknown input are refused in every mode. Refusal messages
/// are distinct, actionable, and redacted — never the statement text.
#[tauri::command]
pub fn execute_mutation(
    app: State<'_, Db900App>,
    session_id: String,
    sql: String,
    confirmed_sql: String,
    typed_word: Option<String>,
    review_id: String,
    request_id: u64,
) -> Result<MutationOutcome, String> {
    app.execute_mutation_for_request(
        &session_id,
        &sql,
        &confirmed_sql,
        typed_word.as_deref(),
        &review_id,
        request_id,
    )
    .map_err(app_error_to_string)
}

/// All stored preferences as `(key, value)` pairs (SPRINT-026 local state).
///
/// Delegates to [`Db900App::get_all_preferences`]. Non-secret by
/// construction; when the local store failed to open, this returns the
/// distinct honest "local state unavailable" refusal.
#[tauri::command]
pub fn get_all_preferences(app: State<'_, Db900App>) -> Result<Vec<(String, String)>, String> {
    app.get_all_preferences().map_err(app_error_to_string)
}

/// Store or update one non-secret preference.
///
/// Delegates to [`Db900App::set_preference`]. Bounds (key length, value
/// size, capped row count) are enforced NATIVELY in the meta crate; a
/// refusal is distinct, honest, and never echoes the content.
#[tauri::command]
pub fn set_preference(app: State<'_, Db900App>, key: String, value: String) -> Result<(), String> {
    app.set_preference(&key, &value)
        .map_err(app_error_to_string)
}

/// Save the single query-tab draft slot (bounded text; restoring a draft
/// never executes anything — that is part-2b renderer UX).
///
/// Delegates to [`Db900App::save_draft`].
#[tauri::command]
pub fn save_draft(app: State<'_, Db900App>, text: String) -> Result<(), String> {
    app.save_draft(&text).map_err(app_error_to_string)
}

/// The current draft text, or `None` when nothing was saved.
///
/// Delegates to [`Db900App::load_draft`].
#[tauri::command]
pub fn load_draft(app: State<'_, Db900App>) -> Result<Option<String>, String> {
    app.load_draft().map_err(app_error_to_string)
}

/// The most recent executed-statement history rows, newest first.
///
/// Delegates to [`Db900App::list_history`]. History is recorded NATIVELY on
/// the execute paths only (the renderer cannot append — no such command
/// exists); `limit` is clamped natively to 1..=the history cap.
#[tauri::command]
pub fn list_history(app: State<'_, Db900App>, limit: usize) -> Result<Vec<HistoryRecord>, String> {
    app.list_history(limit).map_err(app_error_to_string)
}

/// Remove every executed-statement history row (user-controllable).
///
/// Delegates to [`Db900App::clear_history`].
#[tauri::command]
pub fn clear_history(app: State<'_, Db900App>) -> Result<(), String> {
    app.clear_history().map_err(app_error_to_string)
}

/// Map an [`AppError`] into the serializable `String` Tauri commands require.
/// The app core's [`AppError`] is already redaction-safe (it surfaces the
/// adapter's redacted message, never raw driver text), so `Display` is safe.
fn app_error_to_string(e: AppError) -> String {
    e.to_string()
}
