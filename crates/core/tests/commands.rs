//! SPRINT-014 / M0-12 acceptance tests for the centralized command registry.
//!
//! Covers (via the public API only): registry completeness, fail-closed
//! evaluation, safety gates, the seven-menu taxonomy (no `Tools`), and the
//! no-bypass guarantee. Per-gate branch coverage that needs private items
//! (e.g. `Schema`/`AdminExternalIO`/`Unknown` mutation classes) lives as inline
//! unit tests in `src/commands.rs`.

use db900db_core::{
    CapabilityRequirement, CommandAvailability, CommandContext, CommandRegistry, Menu,
    MutationClass, OperationRequirement, SessionMode, TargetType, REGISTRY_VERSION,
};

/// The exhaustive list of MVP command IDs encoded from
/// `product/command-registry.md` §"MVP command inventory". Adding or removing a
/// command in the spec must update both this list and the registry, or these
/// tests fail.
const EXPECTED_IDS: &[&str] = &[
    // File and application
    "file.new_connection",
    "file.open_sqlite",
    "file.close_tab",
    "file.close_session",
    "file.export_scope",
    "app.settings",
    "app.quit",
    // Edit
    "edit.undo",
    "edit.redo",
    "edit.cut",
    "edit.copy",
    "edit.paste",
    "edit.select_all",
    // Database and connection
    "db.connect",
    "db.disconnect",
    "db.reconnect",
    "db.test_profile",
    "db.edit_profile",
    "db.duplicate_profile",
    "db.remove_profile",
    "db.refresh_metadata",
    "db.connection_info",
    "db.request_change_session",
    "db.leave_change_session",
    "object.open",
    "object.copy_qualified_name",
    "object.copy_definition",
    // Query
    "query.new",
    "query.run_current",
    "query.cancel",
    "query.clear_result",
    "activity.clear_history",
    "query.begin",
    "query.commit",
    "query.rollback",
    // Data and results
    "data.browse",
    "data.refresh_page",
    "data.filter",
    "data.sort",
    "data.reset_view",
    "data.next_page",
    "data.previous_page",
    "data.inspect_value",
    "data.copy_display",
    "data.copy_raw",
    "data.copy_typed",
    "data.export_scope",
    // View, navigation, and help
    "view.command_palette",
    "view.focus_cycle",
    "view.context_menu",
    "view.toggle_navigator",
    "view.toggle_inspector",
    "view.toggle_activity",
    "view.find",
    "view.zoom_in",
    "view.zoom_out",
    "view.zoom_reset",
    "view.reset_layout",
    "help.open_local",
    "help.shortcuts",
    "help.privacy",
    "help.diagnostics",
    "help.licenses_about",
];

fn registry() -> CommandRegistry {
    CommandRegistry::new()
}

// ---------------------------------------------------------------------------
// Registry completeness.
// ---------------------------------------------------------------------------

#[test]
fn registry_contains_every_mvp_id() {
    let reg = registry();
    assert_eq!(
        reg.all().len(),
        EXPECTED_IDS.len(),
        "registry size mismatch"
    );
    for id in EXPECTED_IDS {
        assert!(
            reg.get(id).is_some(),
            "missing MVP command descriptor for `{id}`"
        );
    }
}

#[test]
fn registry_has_no_duplicate_or_extra_ids() {
    let reg = registry();
    let mut ids: Vec<&str> = reg.all().iter().map(|d| d.id).collect();
    let total = ids.len();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), total, "duplicate command IDs in the registry");
    // Every registry ID must be in the expected spec set.
    for id in &ids {
        assert!(
            EXPECTED_IDS.contains(id),
            "registry contains unexpected id `{id}` not in the spec inventory"
        );
    }
}

#[test]
fn registry_version_is_one() {
    assert_eq!(REGISTRY_VERSION, 1);
}

// ---------------------------------------------------------------------------
// Fail-closed.
// ---------------------------------------------------------------------------

#[test]
fn unknown_command_id_is_disabled() {
    let reg = registry();
    let ctx = CommandContext {
        connected: true,
        session_mode: SessionMode::WriteEnabled,
        has_active_operation: false,
        capability_verified: true,
        target_type: None,
    };
    let avail = reg.evaluate("does.not.exist", &ctx);
    assert!(avail.is_disabled());
    assert_eq!(avail.reason(), Some("unknown command"));
}

#[test]
fn unverified_capability_disables_verified_command() {
    let reg = registry();
    // data.browse is a Read, connected, capability-verified command.
    assert_eq!(
        reg.get("data.browse").unwrap().engine_capability,
        CapabilityRequirement::Verified
    );
    let ctx = CommandContext {
        connected: true,
        session_mode: SessionMode::ReadOnly,
        has_active_operation: false,
        capability_verified: false,
        target_type: None,
    };
    let avail = reg.evaluate("data.browse", &ctx);
    assert!(avail.is_disabled());
    let reason = avail.reason().expect("disabled needs a reason");
    assert!(reason.contains("capability"), "reason was: {reason}");
}

// ---------------------------------------------------------------------------
// Safety gates.
// ---------------------------------------------------------------------------

/// A connected Read command is disabled when disconnected.
#[test]
fn disconnected_blocks_connected_command() {
    let reg = registry();
    let desc = reg.get("data.browse").unwrap();
    assert!(desc.session_requirement.requires_connection);

    let connected = CommandContext {
        connected: true,
        session_mode: SessionMode::ReadOnly,
        has_active_operation: false,
        capability_verified: true,
        target_type: None,
    };
    assert!(reg.evaluate("data.browse", &connected).is_enabled());

    let disconnected = CommandContext {
        connected: false,
        ..connected
    };
    let avail = reg.evaluate("data.browse", &disconnected);
    assert!(avail.is_disabled());
    assert!(avail.reason().unwrap().to_lowercase().contains("connect"));
}

/// A write/data-write command is disabled in a read-only (Safe) session.
#[test]
fn read_only_session_blocks_write_command() {
    let reg = registry();
    let desc = reg.get("query.run_current").unwrap();
    assert_eq!(desc.mutation_class(), MutationClass::DataWrite);
    assert!(desc.session_requirement.requires_write);

    let connected_verified = CommandContext {
        connected: true,
        has_active_operation: false,
        capability_verified: true,
        target_type: None,
        ..CommandContext::default()
    };

    let read_only = CommandContext {
        session_mode: SessionMode::ReadOnly,
        ..connected_verified
    };
    let avail = reg.evaluate("query.run_current", &read_only);
    assert!(avail.is_disabled());
    assert!(avail.reason().unwrap().to_lowercase().contains("safe"));

    let write_enabled = CommandContext {
        session_mode: SessionMode::WriteEnabled,
        ..connected_verified
    };
    assert!(reg
        .evaluate("query.run_current", &write_enabled)
        .is_enabled());
}

/// A command requiring an active operation is disabled when nothing runs.
#[test]
fn no_active_operation_blocks_cancel() {
    let reg = registry();
    let desc = reg.get("query.cancel").unwrap();
    assert_eq!(
        desc.operation_conflicts,
        OperationRequirement::RequiresActive
    );

    let idle = CommandContext {
        connected: true,
        session_mode: SessionMode::ReadOnly,
        has_active_operation: false,
        capability_verified: true,
        target_type: None,
    };
    let avail = reg.evaluate("query.cancel", &idle);
    assert!(avail.is_disabled());
    assert!(avail.reason().unwrap().to_lowercase().contains("operation"));

    let active = CommandContext {
        has_active_operation: true,
        ..idle
    };
    assert!(reg.evaluate("query.cancel", &active).is_enabled());
}

/// A `RequiresIdle` command (Run) is blocked while an operation is active.
#[test]
fn active_operation_blocks_run() {
    let reg = registry();
    let desc = reg.get("query.run_current").unwrap();
    assert_eq!(desc.operation_conflicts, OperationRequirement::RequiresIdle);

    let base = CommandContext {
        connected: true,
        session_mode: SessionMode::WriteEnabled,
        capability_verified: true,
        target_type: None,
        ..CommandContext::default()
    };
    assert!(reg.evaluate("query.run_current", &base).is_enabled());

    let busy = CommandContext {
        has_active_operation: true,
        ..base
    };
    let avail = reg.evaluate("query.run_current", &busy);
    assert!(avail.is_disabled());
    assert!(avail.reason().unwrap().to_lowercase().contains("operation"));
}

/// A pure read path is enabled end-to-end in a connected read-only session.
#[test]
fn read_path_is_enabled_in_connected_readonly() {
    let reg = registry();
    let ctx = CommandContext {
        connected: true,
        session_mode: SessionMode::ReadOnly,
        has_active_operation: false,
        capability_verified: true,
        target_type: None,
    };
    assert!(reg.evaluate("data.browse", &ctx).is_enabled());
    assert!(reg.evaluate("object.open", &ctx).is_enabled());
    assert!(reg.evaluate("db.refresh_metadata", &ctx).is_enabled());
}

/// The SPRINT-023c session-mode pair: `db.request_change_session` is the
/// elevation entry (connected, no engine capability barrier on the descriptor
/// itself) and `db.leave_change_session` is its safe counterpart (connected,
/// no operation conflict, no confirmation barrier — de-escalation is always
/// allowed). The native command pair enforces the real gate; the descriptor
/// only carries the taxonomy.
#[test]
fn session_mode_pair_descriptors_are_connected_no_operation() {
    let reg = registry();
    for id in ["db.request_change_session", "db.leave_change_session"] {
        let desc = reg.get(id).unwrap();
        assert!(desc.session_requirement.requires_connection, "{id}");
        assert!(!desc.session_requirement.requires_write, "{id}");
        assert_eq!(desc.operation_conflicts, OperationRequirement::None, "{id}");
        assert_eq!(desc.menu(), Menu::Database, "{id}");
    }
    let write_ctx = CommandContext {
        connected: true,
        session_mode: SessionMode::WriteEnabled,
        has_active_operation: false,
        capability_verified: true,
        target_type: None,
    };
    // De-escalation stays enabled while busy (no operation conflict) and in a
    // write session; the connection gate still blocks it when disconnected.
    assert!(reg
        .evaluate("db.leave_change_session", &write_ctx)
        .is_enabled());
    let busy = CommandContext {
        has_active_operation: true,
        ..write_ctx
    };
    assert!(reg.evaluate("db.leave_change_session", &busy).is_enabled());
    let disconnected = CommandContext {
        connected: false,
        ..write_ctx
    };
    let avail = reg.evaluate("db.leave_change_session", &disconnected);
    assert!(avail.is_disabled());
    assert!(avail.reason().unwrap().to_lowercase().contains("connect"));
}

/// The SPRINT-026b local-activity command (63rd registry id): clearing the
/// local activity history is a LocalState action on a connected session — no
/// write-session barrier, no operation conflict, no engine capability need
/// (it maps to the existing native `clear_history` persistence command, not a
/// new IPC surface).
#[test]
fn activity_clear_history_is_connected_local_no_operation() {
    let reg = registry();
    let desc = reg.get("activity.clear_history").unwrap();
    assert!(desc.session_requirement.requires_connection);
    assert!(!desc.session_requirement.requires_write);
    assert_eq!(desc.operation_conflicts, OperationRequirement::None);
    assert_eq!(desc.mutation_class, MutationClass::LocalState);
    assert_eq!(desc.engine_capability, CapabilityRequirement::LocalOnly);
    assert_eq!(desc.menu(), Menu::Query);

    let connected = CommandContext {
        connected: true,
        session_mode: SessionMode::ReadOnly,
        has_active_operation: true,
        capability_verified: false,
        target_type: None,
    };
    assert!(reg
        .evaluate("activity.clear_history", &connected)
        .is_enabled());

    let disconnected = CommandContext {
        connected: false,
        ..connected
    };
    let avail = reg.evaluate("activity.clear_history", &disconnected);
    assert!(avail.is_disabled());
    assert!(avail.reason().unwrap().to_lowercase().contains("connect"));
}

/// The SPRINT-029 value-copy trio (`data.copy_display` / `data.copy_raw` /
/// `data.copy_typed`): LocalState clipboard actions on a connected session —
/// no write-session barrier, no operation conflict, no engine capability
/// need (the value already crossed the boundary; the copy is renderer-local).
/// Grid values exist only with a session, hence the connection requirement.
#[test]
fn copy_variant_descriptors_are_connected_local_no_operation() {
    let reg = registry();
    for id in ["data.copy_display", "data.copy_raw", "data.copy_typed"] {
        let desc = reg.get(id).unwrap();
        assert!(desc.session_requirement.requires_connection, "{id}");
        assert!(!desc.session_requirement.requires_write, "{id}");
        assert_eq!(desc.operation_conflicts, OperationRequirement::None, "{id}");
        assert_eq!(desc.mutation_class, MutationClass::LocalState, "{id}");
        assert_eq!(
            desc.engine_capability,
            CapabilityRequirement::LocalOnly,
            "{id}"
        );
        assert_eq!(desc.menu(), Menu::Data, "{id}");
    }

    let connected = CommandContext {
        connected: true,
        session_mode: SessionMode::ReadOnly,
        has_active_operation: true,
        capability_verified: false,
        target_type: Some(TargetType::GridCell),
    };
    for id in ["data.copy_display", "data.copy_raw", "data.copy_typed"] {
        assert!(reg.evaluate(id, &connected).is_enabled(), "{id}");
    }

    let disconnected = CommandContext {
        connected: false,
        ..connected
    };
    for id in ["data.copy_display", "data.copy_raw", "data.copy_typed"] {
        let avail = reg.evaluate(id, &disconnected);
        assert!(avail.is_disabled(), "{id}");
        assert!(
            avail.reason().unwrap().to_lowercase().contains("connect"),
            "{id}"
        );
    }
}

// ---------------------------------------------------------------------------
// Taxonomy: exactly seven menus, no Tools, every command maps to one.
// ---------------------------------------------------------------------------

#[test]
fn taxonomy_is_exactly_seven_menus_with_no_tools() {
    let menus = CommandRegistry::menus();
    assert_eq!(menus.len(), 7);
    let names: Vec<&str> = menus.iter().map(|m| m.as_str()).collect();
    assert_eq!(
        names,
        vec!["file", "edit", "database", "query", "data", "view", "help"]
    );
    // No Tools variant exists on the enum; assert by name over all variants.
    for m in menus {
        assert_ne!(m.as_str(), "tools");
    }
}

#[test]
fn every_command_maps_to_one_of_the_seven_menus() {
    let reg = registry();
    let valid: Vec<Menu> = CommandRegistry::menus().to_vec();
    for desc in reg.all() {
        assert!(
            valid.contains(&desc.menu()),
            "command `{}` maps to unknown menu {:?}",
            desc.id,
            desc.menu()
        );
    }
}

#[test]
fn every_menu_has_at_least_one_command() {
    let reg = registry();
    for menu in CommandRegistry::menus() {
        let count = reg.by_menu(*menu).count();
        assert!(count > 0, "menu {:?} has no commands", menu);
    }
}

#[test]
fn known_menu_assignments() {
    let reg = registry();
    assert_eq!(reg.get("file.new_connection").unwrap().menu(), Menu::File);
    assert_eq!(reg.get("edit.undo").unwrap().menu(), Menu::Edit);
    assert_eq!(reg.get("db.connect").unwrap().menu(), Menu::Database);
    assert_eq!(reg.get("query.run_current").unwrap().menu(), Menu::Query);
    assert_eq!(reg.get("data.browse").unwrap().menu(), Menu::Data);
    assert_eq!(reg.get("view.find").unwrap().menu(), Menu::View);
    assert_eq!(reg.get("help.privacy").unwrap().menu(), Menu::Help);
    // Both export aliases land in their respective menus.
    assert_eq!(reg.get("file.export_scope").unwrap().menu(), Menu::File);
    assert_eq!(reg.get("data.export_scope").unwrap().menu(), Menu::Data);
}

// ---------------------------------------------------------------------------
// No bypass.
// ---------------------------------------------------------------------------

/// The no-bypass guarantee is a *compile-time* property of
/// [`CommandAvailability`]: its fields are private and its only constructors are
/// private functions in `commands.rs`. Therefore the *sole* way to obtain an
/// enabled availability is [`CommandRegistry::evaluate`]. This test asserts the
/// observable consequence — every enabled result observed externally came from
/// the evaluator — and documents that a direct construction such as
/// `CommandAvailability::enabled()` would not compile outside that module.
#[test]
fn enabled_availability_only_comes_from_the_evaluator() {
    let reg = registry();
    let ctx = CommandContext {
        connected: true,
        session_mode: SessionMode::ReadOnly,
        has_active_operation: false,
        capability_verified: true,
        target_type: None,
    };
    // The only constructed availability we can observe comes from evaluate().
    let avail = reg.evaluate("data.browse", &ctx);
    assert!(avail.is_enabled());
    assert!(avail.reason().is_none());
    // `CommandAvailability` exposes no constructor or public field, so the line
    // below cannot be written against this type outside `commands.rs`:
    //   let _fake = CommandAvailability { enabled: true, reason: None };
    // (private fields) — nor `CommandAvailability::enabled()` (private fn).
    let _: fn(&CommandAvailability) -> bool = CommandAvailability::is_enabled;
}
