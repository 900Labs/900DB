//! 900DB desktop boundary (Tauri 2 shell).
//!
//! The desktop boundary composes the native core: the M0-04 versioned
//! value/error/envelope contract, the M0-05 deterministic session/operation
//! supervisor, and — as of SPRINT-010 (DB-0010) — the SQLite read-only adapter
//! are linked here via the testable [`app`] core. The session-management +
//! query/cancel/export/mutation surface and — since SPRINT-026 — the
//! non-secret local persistence surface (preferences, drafts, executed
//! statement history) are exposed to the renderer as `#[tauri::command]`
//! handlers in [`commands`]. [`shutdown`] handles native close decisions. Since
//! SPRINT-024 (H1) every custom command is gated by the app ACL manifest
//! (`build.rs` + `capabilities/default.json`, main window only). The renderer
//! is loaded as static local assets only; it has no fs/shell/http/process
//! scope (capability allowlist + CSP, hardened and proven in M0-06).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod commands;
mod shutdown;

fn main() {
    // The desktop boundary composes the native core. The M0-05 supervisor now
    // exists; this debug-only pin keeps the binary in lockstep with the live
    // contract wire version (M0-04 bumped WIRE_VERSION to 1; a stale binary
    // that drifts away from it panics in debug builds rather than silently
    // speaking the wrong protocol).
    debug_assert_eq!(
        db900db_core::ADAPTER_BOUNDARY_VERSION,
        db900db_core::WIRE_VERSION
    );

    tauri::Builder::default()
        .manage(shutdown::State::default())
        .on_window_event(shutdown::window_event)
        // Compose the SPRINT-010 application core (supervisor + read-only
        // SQLite sessions +, since SPRINT-026, the local metadata store) as
        // managed state. It is `Send + Sync + 'static` so Tauri can share it
        // across command handlers.
        //
        // The store is opened in the SETUP hook from the CORE path API
        // `app_data_dir()` (Tauri's PathResolver, no plugin).
        // The resolved directory is native-only state and NEVER
        // crosses IPC. Storage is optional: a path-resolution
        // failure or a store-open failure DEGRADES honestly (no store;
        // sessions/queries unaffected; persistence commands return the
        // distinct "local state unavailable" refusal) — the hook returns
        // `Ok(())` even without a store. The independent quit guard must
        // install before edits are accepted.
        .setup(|app| {
            use tauri::Manager;
            let core = match app.path().app_data_dir() {
                Ok(dir) => app::Db900App::with_meta_dir(&dir),
                Err(_) => {
                    eprintln!(
                        "900DB: app data directory could not be resolved; \
                         local state persistence is disabled"
                    );
                    app::Db900App::new()
                }
            };
            app.manage(core);
            #[cfg(target_os = "macos")]
            shutdown::macos::install(app.handle())?;
            Ok(())
        })
        // Register the IPC command surface. Since SPRINT-024 (H1) the app ACL
        // manifest in `build.rs` makes every command below permission-gated:
        // `capabilities/default.json` (windows ["main"]) grants exactly the
        // generated allow-* permission per command, and the Tauri 2 runtime
        // refuses any invoke from a window whose capability set does not
        // grant it — the help window holds no grant and can invoke nothing.
        // `tests/boundary.rs` pins the registration inventory and the
        // capability allowlist so neither can drift silently.
        .invoke_handler(tauri::generate_handler![
            commands::connect_sqlite,
            commands::discover,
            commands::describe_object,
            commands::execute_query,
            commands::start_query,
            commands::next_batch,
            commands::browse_page,
            commands::cancel_operation,
            commands::export_query,
            commands::help_open,
            commands::review_statement,
            commands::request_change_session,
            commands::leave_change_session,
            commands::execute_mutation,
            commands::close_session,
            commands::get_all_preferences,
            commands::set_preference,
            commands::save_draft,
            commands::load_draft,
            commands::list_history,
            commands::clear_history,
            shutdown::watch_draft_shutdown,
            shutdown::resolve_draft_shutdown,
        ])
        .run(tauri::generate_context!())
        .expect("error while running 900DB desktop skeleton");
}

#[cfg(test)]
mod tests {
    //! The only unit-test home of the binary crate: it exercises the
    //! test-only hook injection and supervisor observation accessors so they
    //! stay reachable in the `--test` compilation of the bin (their full
    //! negative/positive proofs live in `tests/app_mutation.rs` and
    //! `tests/app_export.rs`).

    use std::sync::{Arc, Mutex};

    use super::app::{Confirmation, Db900App, ExportOutcome};

    #[test]
    fn injected_hooks_gate_elevation_and_export_cancel() {
        let shown: std::sync::Arc<Mutex<Vec<Confirmation>>> =
            std::sync::Arc::new(Mutex::new(Vec::new()));
        let confirm: super::app::ConfirmHook = {
            let shown = Arc::clone(&shown);
            Arc::new(move |c| {
                shown.lock().expect("shown mutex poisoned").push(c.clone());
                false
            })
        };
        let save: super::app::SaveDialogHook = Arc::new(|_| None);

        let app = Db900App::with_hooks(save, confirm);
        let info = app.connect_sqlite(":memory:").expect("connect");

        // An in-memory elevation is refused BEFORE any dialog (a read-write
        // reopen would be a different, empty database); nothing was asked.
        let err = app
            .request_change_session(&info.session_id)
            .expect_err("in-memory elevation is refused pre-dialog");
        assert!(format!("{err}").contains("in-memory"));
        assert_eq!(shown.lock().expect("shown").len(), 0);

        // A cancelled native save dialog is the honest non-error outcome.
        let outcome = app
            .export_query(&info.session_id, "SELECT 1", super::app::ExportFormat::Csv)
            .expect("cancel is not an error");
        assert_eq!(outcome, ExportOutcome::Cancelled);

        // The observation accessors are live (supervised read -> Completed).
        app.execute_query(&info.session_id, "SELECT 1")
            .expect("query");
        assert_eq!(
            app.supervisor_operation_state(&info.session_id),
            Some(db900db_core::OperationState::Completed)
        );
        assert!(app.supervisor_session_state(&info.session_id).is_some());
    }
}
