//! SPRINT-024 (H1): the app ACL manifest lists EVERY custom command so
//! `tauri-build` autogenerates `allow-<command>`/`deny-<command>` permissions
//! for them. With the manifest present, the Tauri 2 runtime gates every
//! custom command through the capability allowlist —
//! `capabilities/default.json` (windows ["main"]) grants exactly the
//! generated allow-* permissions, and any other window (the runtime-created
//! help window holds no grant) has NO command access. Keep this list in
//! lockstep with `generate_handler!` in `src/main.rs`; `tests/boundary.rs`
//! pins both sides plus the capability allowlist.
fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rerun-if-changed=src/quit.m");
        cc::Build::new()
            .file("src/quit.m")
            .flag("-fobjc-arc")
            .compile("db900_quit");
    }

    let manifest = tauri_build::AppManifest::new().commands(&[
        "connect_sqlite",
        "discover",
        "describe_object",
        "execute_query",
        "start_query",
        "next_batch",
        "browse_page",
        "cancel_operation",
        "export_query",
        "help_open",
        "review_statement",
        "request_change_session",
        "leave_change_session",
        "execute_mutation",
        "close_session",
        "get_all_preferences",
        "set_preference",
        "save_draft",
        "load_draft",
        "list_history",
        "clear_history",
        "watch_draft_shutdown",
        "resolve_draft_shutdown",
    ]);
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(manifest))
        .expect("failed to run tauri-build");
}
