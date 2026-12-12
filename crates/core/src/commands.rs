//! Centralized, versioned command registry and fail-closed availability
//! evaluator for the accepted seven-menu MVP taxonomy.
//!
//! Every menu, toolbar, context menu, button, shortcut, and command-palette
//! entry point MUST resolve to one stable command ID here and consult the same
//! evaluator. No entry point may reimplement or bypass availability. The
//! evaluator fails closed: an unknown command, an unverified capability, or an
//! unclassified mutation class can never become `Enabled` through optimistic
//! state.
//!
//! This module owns only the *availability* decision (is the action enabled, and
//! if not, a safe non-secret reason). It is core-internal: there is no UI, IPC,
//! async runtime, driver, or engine-specific SQL here. Target/selection
//! applicability is supplied by the renderer as
//! [`CommandContext::target_type`] and re-checked at invocation; the
//! authoritative safety barriers — connection/session, engine capability,
//! mutation class, and operation conflicts — live in this evaluator and are
//! re-evaluated in the native core before any privileged action.

use crate::session::SessionMode;

/// Registry format version. Bumped when the descriptor schema or the MVP
/// inventory changes in a way that downstream consumers must detect.
pub const REGISTRY_VERSION: u32 = 1;

// ===========================================================================
// Seven-menu taxonomy (no `Tools`).
// ===========================================================================

/// The accepted compact static top-level menu taxonomy. MVP deliberately has no
/// generic `Tools` menu; engine-specific accelerators and admin actions are not
/// promoted to a catch-all menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Menu {
    File,
    Edit,
    Database,
    Query,
    Data,
    View,
    Help,
}

/// The seven accepted top-level menus, in canonical display order.
pub const MENUS: [Menu; 7] = [
    Menu::File,
    Menu::Edit,
    Menu::Database,
    Menu::Query,
    Menu::Data,
    Menu::View,
    Menu::Help,
];

impl Menu {
    /// Stable, non-localized identifier for a menu (used for telemetry-free
    /// logging and assertions; never a display label).
    pub fn as_str(self) -> &'static str {
        match self {
            Menu::File => "file",
            Menu::Edit => "edit",
            Menu::Database => "database",
            Menu::Query => "query",
            Menu::Data => "data",
            Menu::View => "view",
            Menu::Help => "help",
        }
    }
}

// ===========================================================================
// Mutation class (the safety-classification axis).
// ===========================================================================

/// What kind of mutation an action performs against a database. Drives the
/// mutation barrier in the evaluator. `Unknown` is the strictest case: an
/// unclassified command is never enabled. The default is `Unknown` so that a
/// descriptor that forgets to classify fails closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum MutationClass {
    /// Pure read; no state change on server or local machine.
    Read,
    /// Changes local UI/session state only (layout, drafts, clipboard, mode).
    LocalState,
    /// Mutates user data (rows/documents).
    DataWrite,
    /// Mutates schema (DDL: create/alter/drop).
    Schema,
    /// Privileged admin or external I/O (backup/restore/shell/network egress).
    AdminExternalIO,
    /// Not yet classified. The evaluator treats this as the strictest barrier
    /// and disables the command in every context.
    #[default]
    Unknown,
}

impl MutationClass {
    /// `true` for classes that may change persisted database state and are
    /// therefore blocked in a read-only (Safe) session.
    fn requires_write_session(self) -> bool {
        matches!(
            self,
            MutationClass::DataWrite | MutationClass::Schema | MutationClass::AdminExternalIO
        )
    }
}

// ===========================================================================
// Supporting descriptor enums.
// ===========================================================================

/// A secondary surface (beyond the primary [`Menu`]) where a command may appear.
/// The primary menu placement is carried separately by [`CommandDescriptor::menu`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Surface {
    /// Command palette.
    Palette,
    /// Toolbar or button.
    Toolbar,
    /// Context (right-click) menu.
    Context,
    /// Home / profiles screen.
    Home,
    /// Connection/query header.
    Header,
    /// Status bar.
    StatusBar,
}

/// Coarse focus/selection target kinds. Used for descriptor completeness and
/// renderer-supplied applicability; the MVP evaluator does not gate on target
/// kind (that refinement is renderer-side and re-checked at invocation).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TargetType {
    /// Application-wide; no specific target.
    Any,
    /// The whole application shell.
    Application,
    /// A saved connection profile.
    Profile,
    /// A profile being authored/edited.
    ProfileDraft,
    /// An active session.
    Session,
    /// An open tab.
    Tab,
    /// A live connection.
    Connection,
    /// A known navigator tree branch (schema/catalog).
    TreeBranch,
    /// A known database object (table/view/collection).
    Object,
    /// A single grid cell.
    GridCell,
    /// A MongoDB document.
    Document,
    /// A scalar value (cell/document field).
    Value,
    /// A text editor (query/form).
    Editor,
    /// A completed/stale result set.
    QueryResult,
    /// A running cancellable operation.
    ActiveOperation,
    /// A result page.
    Page,
}

/// Whether a command needs a negotiated engine/version capability or is local.
///
/// `Verified` is the default (fail-closed): a command whose capability need is
/// forgotten stays disabled until the capability manifest confirms support.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum CapabilityRequirement {
    /// No engine capability negotiation required (local-only action).
    LocalOnly,
    /// Requires `capability_verified == true` in the context.
    #[default]
    Verified,
}

/// How a command relates to an active operation on its session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum OperationRequirement {
    /// Operation state is irrelevant.
    #[default]
    None,
    /// The command acts on an active operation (e.g. Cancel) and is disabled
    /// when nothing is running.
    RequiresActive,
    /// The command conflicts with a running operation (e.g. Run, Begin) and is
    /// disabled while an operation is active on the session.
    RequiresIdle,
}

/// Confirmation barrier before a privileged action fires.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Confirmation {
    /// No confirmation.
    #[default]
    None,
    /// Reviewed-operation dialog.
    Review,
    /// Confirms a typed target/scope.
    TypedTarget,
    /// Prohibited without a separate phase decision.
    Prohibited,
}

/// Resource cost class for budget/backpressure decisions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ResourceCost {
    /// Constant local work (open a menu/form).
    #[default]
    LocalConstant,
    /// Touches only already-cached metadata.
    CachedOnly,
    /// One bounded round-trip to the server.
    BoundedServer,
    /// A long streaming job with cancel/progress.
    StreamingJob,
    /// Not permitted in MVP.
    Prohibited,
}

// ===========================================================================
// Session requirement.
// ===========================================================================

/// Connection/session preconditions for a command. Both fields are `true` by
/// default (most restrictive); the registry sets them explicitly per command.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SessionRequirement {
    /// `true` if the command needs a connected session.
    pub requires_connection: bool,
    /// `true` if the command needs a write-enabled (changes-allowed) session.
    pub requires_write: bool,
}

impl Default for SessionRequirement {
    fn default() -> Self {
        SessionRequirement {
            requires_connection: true,
            requires_write: true,
        }
    }
}

/// Local-only: no connection, no write session required.
const REQ_LOCAL: SessionRequirement = SessionRequirement {
    requires_connection: false,
    requires_write: false,
};
/// Connected, read-only-safe.
const REQ_CONNECTED: SessionRequirement = SessionRequirement {
    requires_connection: true,
    requires_write: false,
};
/// Connected and write-enabled.
const REQ_CHANGES: SessionRequirement = SessionRequirement {
    requires_connection: true,
    requires_write: true,
};

// ===========================================================================
// Command descriptor.
// ===========================================================================

/// Descriptor for one command, including its identity, menu, and prerequisites.
/// Descriptors contain static references and plain values, so the registry can
/// store them in a single static slice.
#[derive(Debug, Clone, Copy)]
pub struct CommandDescriptor {
    /// Stable, namespaced identifier; never derived from translated text.
    pub id: &'static str,
    /// i18n key for the visible label.
    pub label_key: &'static str,
    /// i18n key for the concise intent/description.
    pub description_key: &'static str,
    /// Primary top-level menu (one of the seven).
    pub menu: Menu,
    /// Safety mutation classification.
    pub mutation_class: MutationClass,
    /// Allowed focus/selection target kinds.
    pub targets: &'static [TargetType],
    /// Engine/version capability need, or local-only.
    pub engine_capability: CapabilityRequirement,
    /// Connection/session preconditions.
    pub session_requirement: SessionRequirement,
    /// Relationship to an active operation.
    pub operation_conflicts: OperationRequirement,
    /// Confirmation barrier.
    pub confirmation: Confirmation,
    /// Resource cost class.
    pub resource_cost: ResourceCost,
    /// Secondary surfaces (beyond the primary menu).
    pub placements: &'static [Surface],
    /// Optional platform-normalized accelerator; never the sole path.
    pub shortcut: Option<&'static str>,
    /// Optional static safe unavailable hint; the evaluator supplies the live reason.
    pub unavailable_reason: Option<&'static str>,
    /// Acceptance-evidence IDs required before support (CMD-xxx). Empty when
    /// tracked at the acceptance-evidence table level rather than per command.
    pub evidence: &'static [&'static str],
}

impl CommandDescriptor {
    /// Const-constructible fail-closed base descriptor for the static registry's
    /// struct-update syntax (the trait `Default::default` is not `const`).
    /// `mutation_class` defaults to `Unknown` and capability to `Verified`, so a
    /// forgotten classification/field is disabled in every context.
    pub(crate) const fn empty() -> Self {
        CommandDescriptor {
            id: "",
            label_key: "",
            description_key: "",
            menu: Menu::File,
            mutation_class: MutationClass::Unknown,
            targets: &[],
            engine_capability: CapabilityRequirement::Verified,
            session_requirement: SessionRequirement {
                requires_connection: true,
                requires_write: true,
            },
            operation_conflicts: OperationRequirement::None,
            confirmation: Confirmation::None,
            resource_cost: ResourceCost::LocalConstant,
            placements: &[],
            shortcut: None,
            unavailable_reason: None,
            evidence: &[],
        }
    }
}

impl CommandDescriptor {
    /// Convenience accessor mirroring the contract field name.
    pub fn id(&self) -> &'static str {
        self.id
    }
    /// The single primary menu this command belongs to.
    pub fn menu(&self) -> Menu {
        self.menu
    }
    /// The mutation classification.
    pub fn mutation_class(&self) -> MutationClass {
        self.mutation_class
    }
}

// ===========================================================================
// Evaluation context.
// ===========================================================================

/// Runtime state the evaluator consults. Constructed from supervisor/renderer
/// state at evaluation time (not stored). Defaults are fail-closed: every gate
/// starts in its most restrictive posture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommandContext {
    /// Whether the session is connected to a database.
    pub connected: bool,
    /// Current session write mode.
    pub session_mode: SessionMode,
    /// Whether an operation is currently active on the session.
    pub has_active_operation: bool,
    /// Whether the relevant engine/version capability is verified present.
    pub capability_verified: bool,
    /// The focused/selected target kind, if any (renderer-supplied).
    pub target_type: Option<TargetType>,
}

impl Default for CommandContext {
    fn default() -> Self {
        CommandContext {
            connected: false,
            session_mode: SessionMode::ReadOnly,
            has_active_operation: false,
            capability_verified: false,
            target_type: None,
        }
    }
}

// ===========================================================================
// Command availability (opaque — Enabled is not constructible externally).
// ===========================================================================

/// The availability of a command, decided solely by the registry evaluator.
///
/// # No bypass (compile-time guarantee)
///
/// `Enabled` is **not constructible outside this module**. The struct's fields
/// are private and the only constructors ([`CommandAvailability::enabled`] /
/// [`CommandAvailability::disabled`]) are private functions. The single path to
/// an enabled result is [`CommandRegistry::evaluate`], which runs every gate.
/// No renderer or IPC caller can fabricate an enabled state without going
/// through the evaluator; this is enforced by the type system, not a runtime
/// check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandAvailability {
    enabled: bool,
    reason: Option<String>,
}

impl CommandAvailability {
    /// Private: enabled result, produced only inside the evaluator.
    fn enabled() -> Self {
        CommandAvailability {
            enabled: true,
            reason: None,
        }
    }

    /// Private: disabled result with a safe, non-secret reason.
    fn disabled(reason: impl Into<String>) -> Self {
        CommandAvailability {
            enabled: false,
            reason: Some(reason.into()),
        }
    }

    /// `true` when the command may be invoked in this context.
    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// `true` when the command is gated off in this context.
    pub fn is_disabled(&self) -> bool {
        !self.enabled
    }

    /// The safe, non-secret unavailable reason, if disabled.
    pub fn reason(&self) -> Option<&str> {
        self.reason.as_deref()
    }
}

// ===========================================================================
// Registry.
// ===========================================================================

/// The versioned set of all MVP command descriptors and the fail-closed
/// evaluator. Holds a static slice; cheap to construct and share.
#[derive(Debug, Clone, Copy)]
pub struct CommandRegistry {
    commands: &'static [CommandDescriptor],
}

impl Default for CommandRegistry {
    fn default() -> Self {
        CommandRegistry::new()
    }
}

impl CommandRegistry {
    /// The accepted MVP command inventory.
    pub fn new() -> Self {
        CommandRegistry {
            commands: MVP_COMMANDS,
        }
    }

    /// Look up a descriptor by stable command ID.
    pub fn get(&self, id: &str) -> Option<&CommandDescriptor> {
        self.commands.iter().find(|d| d.id == id)
    }

    /// All MVP descriptors.
    pub fn all(&self) -> &[CommandDescriptor] {
        self.commands
    }

    /// Descriptors whose primary menu is `menu`.
    pub fn by_menu(&self, menu: Menu) -> impl Iterator<Item = &'static CommandDescriptor> + '_ {
        self.commands.iter().filter(move |d| d.menu == menu)
    }

    /// The seven accepted top-level menus.
    pub fn menus() -> &'static [Menu] {
        &MENUS
    }

    /// Fail-closed availability evaluation.
    ///
    /// Checks session state, engine capability, mutation class, and operation
    /// conflicts before returning `Enabled` or a safe unavailable reason.
    /// An unknown command ID, an unverified capability, or an unclassified
    /// mutation class always yields `Disabled`.
    pub fn evaluate(&self, id: &str, context: &CommandContext) -> CommandAvailability {
        let Some(descriptor) = self.get(id) else {
            return CommandAvailability::disabled("unknown command");
        };
        evaluate_descriptor(descriptor, context)
    }
}

/// Internal: evaluate one descriptor against a context. Private so that only
/// [`CommandRegistry::evaluate`] (and inline unit tests) reach it; the
/// `Enabled` constructor it calls is also private.
fn evaluate_descriptor(
    descriptor: &CommandDescriptor,
    context: &CommandContext,
) -> CommandAvailability {
    // Step 2: connection/session/transaction state.
    if descriptor.session_requirement.requires_connection && !context.connected {
        return CommandAvailability::disabled("connect to a database first");
    }
    if descriptor.session_requirement.requires_write
        && context.session_mode == SessionMode::ReadOnly
    {
        return CommandAvailability::disabled("unavailable in safe session");
    }

    // Step 3: engine/version capability from the accepted manifest.
    if descriptor.engine_capability == CapabilityRequirement::Verified
        && !context.capability_verified
    {
        return CommandAvailability::disabled("this engine/version capability is not verified");
    }

    // Step 4: mutation class. Unknown is the strictest barrier and is disabled
    // in every context; mutating classes are blocked in a read-only session.
    match descriptor.mutation_class {
        MutationClass::Unknown => {
            return CommandAvailability::disabled("command mutation class is unclassified");
        }
        class
            if class.requires_write_session() && context.session_mode == SessionMode::ReadOnly =>
        {
            return CommandAvailability::disabled("unavailable in safe session");
        }
        _ => {}
    }

    // Step 5: operation conflicts / concurrency budget.
    match descriptor.operation_conflicts {
        OperationRequirement::RequiresActive if !context.has_active_operation => {
            return CommandAvailability::disabled("no active operation to cancel");
        }
        OperationRequirement::RequiresIdle if context.has_active_operation => {
            return CommandAvailability::disabled(
                "unavailable while another operation uses this session",
            );
        }
        _ => {}
    }

    // Step 6: present enabled state. Target applicability (step 1) and the
    // pre-invocation re-check (step 7) are renderer/core-invocation concerns.
    CommandAvailability::enabled()
}

// ---------------------------------------------------------------------------
// MVP command inventory. Every command ID from the command-registry.md tables.
// i18n keys are mechanical (`{id}.label` / `{id}.description`); evidence is
// tracked at the CMD-001..012 acceptance-evidence level unless noted.
// ---------------------------------------------------------------------------

/// Helper to keep label/description keys mechanical and consistent.
const fn label(id: &'static str) -> &'static str {
    id
}

const TGT_ANY: &[TargetType] = &[TargetType::Any];
const TGT_APP: &[TargetType] = &[TargetType::Application];

const MVP_COMMANDS: &[CommandDescriptor] = &[
    // ---- File and application ----
    CommandDescriptor {
        id: "file.new_connection",
        label_key: label("file.new_connection"),
        description_key: "file.new_connection.description",
        menu: Menu::File,
        mutation_class: MutationClass::LocalState,
        targets: &[TargetType::ProfileDraft],
        engine_capability: CapabilityRequirement::LocalOnly,
        session_requirement: REQ_LOCAL,
        operation_conflicts: OperationRequirement::None,
        confirmation: Confirmation::None,
        resource_cost: ResourceCost::LocalConstant,
        placements: &[Surface::Palette, Surface::Home],
        shortcut: Some("Mod+N"),
        ..CommandDescriptor::empty()
    },
    CommandDescriptor {
        id: "file.open_sqlite",
        label_key: label("file.open_sqlite"),
        description_key: "file.open_sqlite.description",
        menu: Menu::File,
        mutation_class: MutationClass::LocalState,
        targets: &[TargetType::ProfileDraft],
        engine_capability: CapabilityRequirement::LocalOnly,
        session_requirement: REQ_LOCAL,
        operation_conflicts: OperationRequirement::None,
        confirmation: Confirmation::None,
        resource_cost: ResourceCost::LocalConstant,
        placements: &[Surface::Palette, Surface::Home],
        shortcut: Some("Mod+O"),
        ..CommandDescriptor::empty()
    },
    CommandDescriptor {
        id: "file.close_tab",
        label_key: label("file.close_tab"),
        description_key: "file.close_tab.description",
        menu: Menu::File,
        mutation_class: MutationClass::LocalState,
        targets: &[TargetType::Tab],
        engine_capability: CapabilityRequirement::LocalOnly,
        session_requirement: REQ_LOCAL,
        operation_conflicts: OperationRequirement::None,
        confirmation: Confirmation::None,
        resource_cost: ResourceCost::LocalConstant,
        placements: &[Surface::Context, Surface::Palette],
        shortcut: Some("Mod+W"),
        ..CommandDescriptor::empty()
    },
    CommandDescriptor {
        id: "file.close_session",
        label_key: label("file.close_session"),
        description_key: "file.close_session.description",
        menu: Menu::File,
        mutation_class: MutationClass::LocalState,
        targets: &[TargetType::Session],
        engine_capability: CapabilityRequirement::LocalOnly,
        session_requirement: REQ_LOCAL,
        operation_conflicts: OperationRequirement::None,
        confirmation: Confirmation::None,
        resource_cost: ResourceCost::LocalConstant,
        placements: &[Surface::Palette],
        shortcut: None,
        ..CommandDescriptor::empty()
    },
    CommandDescriptor {
        id: "file.export_scope",
        label_key: label("file.export_scope"),
        description_key: "file.export_scope.description",
        menu: Menu::File,
        mutation_class: MutationClass::Read,
        targets: &[
            TargetType::QueryResult,
            TargetType::Object,
            TargetType::GridCell,
            TargetType::Page,
        ],
        engine_capability: CapabilityRequirement::Verified,
        session_requirement: REQ_CONNECTED,
        operation_conflicts: OperationRequirement::None,
        confirmation: Confirmation::TypedTarget,
        resource_cost: ResourceCost::StreamingJob,
        placements: &[Surface::Toolbar, Surface::Context, Surface::Palette],
        shortcut: Some("Mod+Shift+E"),
        ..CommandDescriptor::empty()
    },
    CommandDescriptor {
        id: "app.settings",
        label_key: label("app.settings"),
        description_key: "app.settings.description",
        menu: Menu::File,
        mutation_class: MutationClass::LocalState,
        targets: TGT_ANY,
        engine_capability: CapabilityRequirement::LocalOnly,
        session_requirement: REQ_LOCAL,
        operation_conflicts: OperationRequirement::None,
        confirmation: Confirmation::None,
        resource_cost: ResourceCost::LocalConstant,
        placements: &[Surface::Palette],
        shortcut: None,
        ..CommandDescriptor::empty()
    },
    CommandDescriptor {
        id: "app.quit",
        label_key: label("app.quit"),
        description_key: "app.quit.description",
        menu: Menu::File,
        mutation_class: MutationClass::LocalState,
        targets: TGT_APP,
        engine_capability: CapabilityRequirement::LocalOnly,
        session_requirement: REQ_LOCAL,
        operation_conflicts: OperationRequirement::None,
        confirmation: Confirmation::None,
        resource_cost: ResourceCost::LocalConstant,
        placements: &[],
        shortcut: None,
        ..CommandDescriptor::empty()
    },
    // ---- Edit ----
    CommandDescriptor {
        id: "edit.undo",
        label_key: label("edit.undo"),
        description_key: "edit.undo.description",
        menu: Menu::Edit,
        mutation_class: MutationClass::LocalState,
        targets: &[TargetType::Editor],
        engine_capability: CapabilityRequirement::LocalOnly,
        session_requirement: REQ_LOCAL,
        operation_conflicts: OperationRequirement::None,
        confirmation: Confirmation::None,
        resource_cost: ResourceCost::LocalConstant,
        placements: &[Surface::Palette],
        shortcut: None,
        ..CommandDescriptor::empty()
    },
    CommandDescriptor {
        id: "edit.redo",
        label_key: label("edit.redo"),
        description_key: "edit.redo.description",
        menu: Menu::Edit,
        mutation_class: MutationClass::LocalState,
        targets: &[TargetType::Editor],
        engine_capability: CapabilityRequirement::LocalOnly,
        session_requirement: REQ_LOCAL,
        operation_conflicts: OperationRequirement::None,
        confirmation: Confirmation::None,
        resource_cost: ResourceCost::LocalConstant,
        placements: &[Surface::Palette],
        shortcut: None,
        ..CommandDescriptor::empty()
    },
    CommandDescriptor {
        id: "edit.cut",
        label_key: label("edit.cut"),
        description_key: "edit.cut.description",
        menu: Menu::Edit,
        mutation_class: MutationClass::LocalState,
        targets: &[TargetType::Editor, TargetType::Value],
        engine_capability: CapabilityRequirement::LocalOnly,
        session_requirement: REQ_LOCAL,
        operation_conflicts: OperationRequirement::None,
        confirmation: Confirmation::None,
        resource_cost: ResourceCost::LocalConstant,
        placements: &[Surface::Context, Surface::Palette],
        shortcut: None,
        ..CommandDescriptor::empty()
    },
    CommandDescriptor {
        id: "edit.copy",
        label_key: label("edit.copy"),
        description_key: "edit.copy.description",
        menu: Menu::Edit,
        mutation_class: MutationClass::LocalState,
        targets: &[TargetType::Editor, TargetType::Value, TargetType::GridCell],
        engine_capability: CapabilityRequirement::LocalOnly,
        session_requirement: REQ_LOCAL,
        operation_conflicts: OperationRequirement::None,
        confirmation: Confirmation::None,
        resource_cost: ResourceCost::LocalConstant,
        placements: &[Surface::Context, Surface::Palette],
        shortcut: None,
        ..CommandDescriptor::empty()
    },
    CommandDescriptor {
        id: "edit.paste",
        label_key: label("edit.paste"),
        description_key: "edit.paste.description",
        menu: Menu::Edit,
        mutation_class: MutationClass::LocalState,
        targets: &[TargetType::Editor, TargetType::Value],
        engine_capability: CapabilityRequirement::LocalOnly,
        session_requirement: REQ_LOCAL,
        operation_conflicts: OperationRequirement::None,
        confirmation: Confirmation::None,
        resource_cost: ResourceCost::LocalConstant,
        placements: &[Surface::Context, Surface::Palette],
        shortcut: None,
        ..CommandDescriptor::empty()
    },
    CommandDescriptor {
        id: "edit.select_all",
        label_key: label("edit.select_all"),
        description_key: "edit.select_all.description",
        menu: Menu::Edit,
        mutation_class: MutationClass::LocalState,
        targets: &[TargetType::Editor, TargetType::GridCell, TargetType::Page],
        engine_capability: CapabilityRequirement::LocalOnly,
        session_requirement: REQ_LOCAL,
        operation_conflicts: OperationRequirement::None,
        confirmation: Confirmation::None,
        resource_cost: ResourceCost::LocalConstant,
        placements: &[Surface::Context],
        shortcut: None,
        ..CommandDescriptor::empty()
    },
    // ---- Database and connection ----
    CommandDescriptor {
        id: "db.connect",
        label_key: label("db.connect"),
        description_key: "db.connect.description",
        menu: Menu::Database,
        mutation_class: MutationClass::Read,
        targets: &[TargetType::Profile],
        engine_capability: CapabilityRequirement::LocalOnly,
        session_requirement: REQ_LOCAL,
        operation_conflicts: OperationRequirement::None,
        confirmation: Confirmation::Review,
        resource_cost: ResourceCost::BoundedServer,
        placements: &[Surface::Context, Surface::Palette],
        shortcut: None,
        ..CommandDescriptor::empty()
    },
    CommandDescriptor {
        id: "db.disconnect",
        label_key: label("db.disconnect"),
        description_key: "db.disconnect.description",
        menu: Menu::Database,
        mutation_class: MutationClass::LocalState,
        targets: &[TargetType::Connection, TargetType::Session],
        engine_capability: CapabilityRequirement::LocalOnly,
        session_requirement: REQ_CONNECTED,
        operation_conflicts: OperationRequirement::None,
        confirmation: Confirmation::None,
        resource_cost: ResourceCost::LocalConstant,
        placements: &[Surface::Context, Surface::Header, Surface::Palette],
        shortcut: None,
        ..CommandDescriptor::empty()
    },
    CommandDescriptor {
        id: "db.reconnect",
        label_key: label("db.reconnect"),
        description_key: "db.reconnect.description",
        menu: Menu::Database,
        mutation_class: MutationClass::Read,
        targets: &[TargetType::Connection],
        engine_capability: CapabilityRequirement::LocalOnly,
        session_requirement: REQ_LOCAL,
        operation_conflicts: OperationRequirement::None,
        confirmation: Confirmation::Review,
        resource_cost: ResourceCost::BoundedServer,
        placements: &[Surface::Context, Surface::Palette],
        shortcut: None,
        ..CommandDescriptor::empty()
    },
    CommandDescriptor {
        id: "db.test_profile",
        label_key: label("db.test_profile"),
        description_key: "db.test_profile.description",
        menu: Menu::Database,
        mutation_class: MutationClass::Read,
        targets: &[TargetType::ProfileDraft],
        engine_capability: CapabilityRequirement::LocalOnly,
        session_requirement: REQ_LOCAL,
        operation_conflicts: OperationRequirement::None,
        confirmation: Confirmation::None,
        resource_cost: ResourceCost::BoundedServer,
        placements: &[Surface::Context, Surface::Palette],
        shortcut: None,
        ..CommandDescriptor::empty()
    },
    CommandDescriptor {
        id: "db.edit_profile",
        label_key: label("db.edit_profile"),
        description_key: "db.edit_profile.description",
        menu: Menu::Database,
        mutation_class: MutationClass::LocalState,
        targets: &[TargetType::Profile],
        engine_capability: CapabilityRequirement::LocalOnly,
        session_requirement: REQ_LOCAL,
        operation_conflicts: OperationRequirement::None,
        confirmation: Confirmation::None,
        resource_cost: ResourceCost::LocalConstant,
        placements: &[Surface::Context, Surface::Palette],
        shortcut: None,
        ..CommandDescriptor::empty()
    },
    CommandDescriptor {
        id: "db.duplicate_profile",
        label_key: label("db.duplicate_profile"),
        description_key: "db.duplicate_profile.description",
        menu: Menu::Database,
        mutation_class: MutationClass::LocalState,
        targets: &[TargetType::Profile],
        engine_capability: CapabilityRequirement::LocalOnly,
        session_requirement: REQ_LOCAL,
        operation_conflicts: OperationRequirement::None,
        confirmation: Confirmation::None,
        resource_cost: ResourceCost::LocalConstant,
        placements: &[Surface::Context, Surface::Palette],
        shortcut: None,
        ..CommandDescriptor::empty()
    },
    CommandDescriptor {
        id: "db.remove_profile",
        label_key: label("db.remove_profile"),
        description_key: "db.remove_profile.description",
        menu: Menu::Database,
        mutation_class: MutationClass::LocalState,
        targets: &[TargetType::Profile],
        engine_capability: CapabilityRequirement::LocalOnly,
        session_requirement: REQ_LOCAL,
        operation_conflicts: OperationRequirement::None,
        confirmation: Confirmation::Review,
        resource_cost: ResourceCost::LocalConstant,
        placements: &[Surface::Context, Surface::Palette],
        shortcut: None,
        ..CommandDescriptor::empty()
    },
    CommandDescriptor {
        id: "db.refresh_metadata",
        label_key: label("db.refresh_metadata"),
        description_key: "db.refresh_metadata.description",
        menu: Menu::Database,
        mutation_class: MutationClass::Read,
        targets: &[TargetType::TreeBranch],
        engine_capability: CapabilityRequirement::Verified,
        session_requirement: REQ_CONNECTED,
        operation_conflicts: OperationRequirement::None,
        confirmation: Confirmation::None,
        resource_cost: ResourceCost::BoundedServer,
        placements: &[Surface::Toolbar, Surface::Context, Surface::Palette],
        shortcut: None,
        ..CommandDescriptor::empty()
    },
    CommandDescriptor {
        id: "db.connection_info",
        label_key: label("db.connection_info"),
        description_key: "db.connection_info.description",
        menu: Menu::Database,
        mutation_class: MutationClass::Read,
        targets: &[TargetType::Profile, TargetType::Session],
        engine_capability: CapabilityRequirement::LocalOnly,
        session_requirement: REQ_CONNECTED,
        operation_conflicts: OperationRequirement::None,
        confirmation: Confirmation::None,
        resource_cost: ResourceCost::CachedOnly,
        placements: &[Surface::Context, Surface::Palette],
        shortcut: None,
        ..CommandDescriptor::empty()
    },
    CommandDescriptor {
        id: "db.request_change_session",
        label_key: label("db.request_change_session"),
        description_key: "db.request_change_session.description",
        menu: Menu::Database,
        mutation_class: MutationClass::LocalState,
        targets: &[TargetType::Session],
        engine_capability: CapabilityRequirement::Verified,
        // Available in a connected *read-only* session: that is precisely when
        // the user requests changes. requires_write is therefore false.
        session_requirement: REQ_CONNECTED,
        operation_conflicts: OperationRequirement::None,
        confirmation: Confirmation::Review,
        resource_cost: ResourceCost::LocalConstant,
        placements: &[Surface::Context, Surface::Palette],
        shortcut: None,
        ..CommandDescriptor::empty()
    },
    CommandDescriptor {
        id: "db.leave_change_session",
        label_key: label("db.leave_change_session"),
        description_key: "db.leave_change_session.description",
        menu: Menu::Database,
        mutation_class: MutationClass::LocalState,
        targets: &[TargetType::Session],
        // Returning to safe mode needs no negotiated engine capability: it is
        // a supervisor demotion plus a fresh read-only open.
        engine_capability: CapabilityRequirement::LocalOnly,
        // Available in a connected *write-enabled* session: that is precisely
        // when the user can return to safe mode. `requires_write` is false so
        // the evaluator itself never blocks the (safe) de-escalation; the
        // renderer mirror gates the one-way direction honestly.
        session_requirement: REQ_CONNECTED,
        operation_conflicts: OperationRequirement::None,
        confirmation: Confirmation::None,
        resource_cost: ResourceCost::LocalConstant,
        placements: &[Surface::Context, Surface::Palette],
        shortcut: None,
        ..CommandDescriptor::empty()
    },
    CommandDescriptor {
        id: "object.open",
        label_key: label("object.open"),
        description_key: "object.open.description",
        menu: Menu::Database,
        mutation_class: MutationClass::Read,
        targets: &[TargetType::Object],
        engine_capability: CapabilityRequirement::Verified,
        session_requirement: REQ_CONNECTED,
        operation_conflicts: OperationRequirement::None,
        confirmation: Confirmation::None,
        resource_cost: ResourceCost::CachedOnly,
        placements: &[Surface::Context, Surface::Palette],
        shortcut: Some("Enter"),
        ..CommandDescriptor::empty()
    },
    CommandDescriptor {
        id: "object.copy_qualified_name",
        label_key: label("object.copy_qualified_name"),
        description_key: "object.copy_qualified_name.description",
        menu: Menu::Database,
        mutation_class: MutationClass::Read,
        targets: &[TargetType::Object],
        engine_capability: CapabilityRequirement::LocalOnly,
        session_requirement: REQ_CONNECTED,
        operation_conflicts: OperationRequirement::None,
        confirmation: Confirmation::None,
        resource_cost: ResourceCost::CachedOnly,
        placements: &[Surface::Context, Surface::Palette],
        shortcut: None,
        ..CommandDescriptor::empty()
    },
    CommandDescriptor {
        id: "object.copy_definition",
        label_key: label("object.copy_definition"),
        description_key: "object.copy_definition.description",
        menu: Menu::Database,
        mutation_class: MutationClass::Read,
        targets: &[TargetType::Object],
        engine_capability: CapabilityRequirement::Verified,
        session_requirement: REQ_CONNECTED,
        operation_conflicts: OperationRequirement::None,
        confirmation: Confirmation::None,
        resource_cost: ResourceCost::CachedOnly,
        placements: &[Surface::Context],
        shortcut: None,
        ..CommandDescriptor::empty()
    },
    // ---- Query ----
    CommandDescriptor {
        id: "query.new",
        label_key: label("query.new"),
        description_key: "query.new.description",
        menu: Menu::Query,
        mutation_class: MutationClass::LocalState,
        targets: &[TargetType::Connection, TargetType::Object],
        engine_capability: CapabilityRequirement::LocalOnly,
        session_requirement: REQ_CONNECTED,
        operation_conflicts: OperationRequirement::None,
        confirmation: Confirmation::None,
        resource_cost: ResourceCost::LocalConstant,
        placements: &[Surface::Header, Surface::Context, Surface::Palette],
        shortcut: Some("Mod+T"),
        ..CommandDescriptor::empty()
    },
    CommandDescriptor {
        id: "query.run_current",
        label_key: label("query.run_current"),
        description_key: "query.run_current.description",
        menu: Menu::Query,
        // User-authored execution can mutate; carries the write barrier at the
        // command level. Per-statement read/write/DDL classification refines
        // this at execution behind DEC-0003's reviewed-operation dialog.
        mutation_class: MutationClass::DataWrite,
        targets: &[TargetType::Editor],
        engine_capability: CapabilityRequirement::Verified,
        session_requirement: REQ_CHANGES,
        operation_conflicts: OperationRequirement::RequiresIdle,
        confirmation: Confirmation::Review,
        resource_cost: ResourceCost::BoundedServer,
        placements: &[Surface::Toolbar, Surface::Context, Surface::Palette],
        shortcut: Some("Mod+Enter"),
        ..CommandDescriptor::empty()
    },
    CommandDescriptor {
        id: "query.cancel",
        label_key: label("query.cancel"),
        description_key: "query.cancel.description",
        menu: Menu::Query,
        mutation_class: MutationClass::LocalState,
        targets: &[TargetType::ActiveOperation],
        engine_capability: CapabilityRequirement::LocalOnly,
        session_requirement: REQ_CONNECTED,
        operation_conflicts: OperationRequirement::RequiresActive,
        confirmation: Confirmation::None,
        resource_cost: ResourceCost::LocalConstant,
        placements: &[Surface::Toolbar, Surface::Palette],
        shortcut: Some("Mod+."),
        ..CommandDescriptor::empty()
    },
    CommandDescriptor {
        id: "query.clear_result",
        label_key: label("query.clear_result"),
        description_key: "query.clear_result.description",
        menu: Menu::Query,
        mutation_class: MutationClass::LocalState,
        targets: &[TargetType::QueryResult],
        engine_capability: CapabilityRequirement::LocalOnly,
        session_requirement: REQ_LOCAL,
        operation_conflicts: OperationRequirement::None,
        confirmation: Confirmation::None,
        resource_cost: ResourceCost::LocalConstant,
        placements: &[Surface::Toolbar, Surface::Palette],
        shortcut: None,
        ..CommandDescriptor::empty()
    },
    CommandDescriptor {
        id: "activity.clear_history",
        label_key: label("activity.clear_history"),
        description_key: "activity.clear_history.description",
        menu: Menu::Query,
        // Clearing the LOCAL activity list: no database statement is touched.
        // Requires a connection because history exists only alongside
        // executed statements on a session (BUILD-SPEC §3.1: history is
        // local, capped, user-controllable). Maps to the existing native
        // `clear_history` persistence command — no new IPC surface.
        mutation_class: MutationClass::LocalState,
        targets: TGT_ANY,
        engine_capability: CapabilityRequirement::LocalOnly,
        session_requirement: REQ_CONNECTED,
        operation_conflicts: OperationRequirement::None,
        confirmation: Confirmation::None,
        resource_cost: ResourceCost::LocalConstant,
        placements: &[Surface::Toolbar, Surface::Palette],
        shortcut: None,
        ..CommandDescriptor::empty()
    },
    CommandDescriptor {
        id: "query.begin",
        label_key: label("query.begin"),
        description_key: "query.begin.description",
        menu: Menu::Query,
        mutation_class: MutationClass::LocalState,
        targets: &[TargetType::Connection],
        engine_capability: CapabilityRequirement::Verified,
        session_requirement: REQ_CHANGES,
        operation_conflicts: OperationRequirement::RequiresIdle,
        confirmation: Confirmation::Review,
        resource_cost: ResourceCost::LocalConstant,
        placements: &[Surface::Palette],
        shortcut: None,
        ..CommandDescriptor::empty()
    },
    CommandDescriptor {
        id: "query.commit",
        label_key: label("query.commit"),
        description_key: "query.commit.description",
        menu: Menu::Query,
        // Commit applies pending mutations: data-write barrier.
        mutation_class: MutationClass::DataWrite,
        targets: &[TargetType::Connection],
        engine_capability: CapabilityRequirement::Verified,
        session_requirement: REQ_CHANGES,
        operation_conflicts: OperationRequirement::RequiresIdle,
        confirmation: Confirmation::Review,
        resource_cost: ResourceCost::BoundedServer,
        placements: &[Surface::Palette],
        shortcut: None,
        ..CommandDescriptor::empty()
    },
    CommandDescriptor {
        id: "query.rollback",
        label_key: label("query.rollback"),
        description_key: "query.rollback.description",
        menu: Menu::Query,
        mutation_class: MutationClass::LocalState,
        targets: &[TargetType::Connection],
        engine_capability: CapabilityRequirement::Verified,
        session_requirement: REQ_CHANGES,
        operation_conflicts: OperationRequirement::RequiresIdle,
        confirmation: Confirmation::None,
        resource_cost: ResourceCost::BoundedServer,
        placements: &[Surface::Palette],
        shortcut: None,
        ..CommandDescriptor::empty()
    },
    // ---- Data and results ----
    CommandDescriptor {
        id: "data.browse",
        label_key: label("data.browse"),
        description_key: "data.browse.description",
        menu: Menu::Data,
        mutation_class: MutationClass::Read,
        targets: &[TargetType::Object],
        engine_capability: CapabilityRequirement::Verified,
        session_requirement: REQ_CONNECTED,
        operation_conflicts: OperationRequirement::None,
        confirmation: Confirmation::None,
        resource_cost: ResourceCost::BoundedServer,
        placements: &[Surface::Context, Surface::Toolbar, Surface::Palette],
        shortcut: None,
        ..CommandDescriptor::empty()
    },
    CommandDescriptor {
        id: "data.refresh_page",
        label_key: label("data.refresh_page"),
        description_key: "data.refresh_page.description",
        menu: Menu::Data,
        mutation_class: MutationClass::Read,
        targets: &[TargetType::Page],
        engine_capability: CapabilityRequirement::Verified,
        session_requirement: REQ_CONNECTED,
        operation_conflicts: OperationRequirement::None,
        confirmation: Confirmation::None,
        resource_cost: ResourceCost::BoundedServer,
        placements: &[Surface::Toolbar, Surface::Palette],
        shortcut: None,
        ..CommandDescriptor::empty()
    },
    CommandDescriptor {
        id: "data.filter",
        label_key: label("data.filter"),
        description_key: "data.filter.description",
        menu: Menu::Data,
        mutation_class: MutationClass::Read,
        targets: &[TargetType::QueryResult],
        engine_capability: CapabilityRequirement::Verified,
        session_requirement: REQ_CONNECTED,
        operation_conflicts: OperationRequirement::None,
        confirmation: Confirmation::None,
        resource_cost: ResourceCost::BoundedServer,
        placements: &[Surface::Toolbar, Surface::Context, Surface::Palette],
        shortcut: None,
        ..CommandDescriptor::empty()
    },
    CommandDescriptor {
        id: "data.sort",
        label_key: label("data.sort"),
        description_key: "data.sort.description",
        menu: Menu::Data,
        mutation_class: MutationClass::Read,
        targets: &[TargetType::QueryResult],
        engine_capability: CapabilityRequirement::Verified,
        session_requirement: REQ_CONNECTED,
        operation_conflicts: OperationRequirement::None,
        confirmation: Confirmation::None,
        resource_cost: ResourceCost::BoundedServer,
        placements: &[Surface::Context, Surface::Palette],
        shortcut: None,
        ..CommandDescriptor::empty()
    },
    CommandDescriptor {
        id: "data.reset_view",
        label_key: label("data.reset_view"),
        description_key: "data.reset_view.description",
        menu: Menu::Data,
        mutation_class: MutationClass::Read,
        targets: &[TargetType::QueryResult],
        engine_capability: CapabilityRequirement::Verified,
        session_requirement: REQ_CONNECTED,
        operation_conflicts: OperationRequirement::None,
        confirmation: Confirmation::None,
        resource_cost: ResourceCost::BoundedServer,
        placements: &[Surface::Toolbar, Surface::Palette],
        shortcut: None,
        ..CommandDescriptor::empty()
    },
    CommandDescriptor {
        id: "data.next_page",
        label_key: label("data.next_page"),
        description_key: "data.next_page.description",
        menu: Menu::Data,
        mutation_class: MutationClass::Read,
        targets: &[TargetType::Page],
        engine_capability: CapabilityRequirement::Verified,
        session_requirement: REQ_CONNECTED,
        operation_conflicts: OperationRequirement::None,
        confirmation: Confirmation::None,
        resource_cost: ResourceCost::BoundedServer,
        placements: &[Surface::Toolbar, Surface::Palette],
        shortcut: None,
        ..CommandDescriptor::empty()
    },
    CommandDescriptor {
        id: "data.previous_page",
        label_key: label("data.previous_page"),
        description_key: "data.previous_page.description",
        menu: Menu::Data,
        mutation_class: MutationClass::Read,
        targets: &[TargetType::Page],
        engine_capability: CapabilityRequirement::Verified,
        session_requirement: REQ_CONNECTED,
        operation_conflicts: OperationRequirement::None,
        confirmation: Confirmation::None,
        resource_cost: ResourceCost::BoundedServer,
        placements: &[Surface::Toolbar, Surface::Palette],
        shortcut: None,
        ..CommandDescriptor::empty()
    },
    CommandDescriptor {
        id: "data.inspect_value",
        label_key: label("data.inspect_value"),
        description_key: "data.inspect_value.description",
        menu: Menu::Data,
        mutation_class: MutationClass::LocalState,
        targets: &[TargetType::GridCell, TargetType::Document],
        engine_capability: CapabilityRequirement::LocalOnly,
        session_requirement: REQ_CONNECTED,
        operation_conflicts: OperationRequirement::None,
        confirmation: Confirmation::None,
        resource_cost: ResourceCost::LocalConstant,
        placements: &[Surface::Context, Surface::Toolbar, Surface::Palette],
        shortcut: None,
        ..CommandDescriptor::empty()
    },
    CommandDescriptor {
        id: "data.copy_display",
        label_key: label("data.copy_display"),
        description_key: "data.copy_display.description",
        menu: Menu::Data,
        mutation_class: MutationClass::LocalState,
        targets: &[TargetType::GridCell, TargetType::Value],
        engine_capability: CapabilityRequirement::LocalOnly,
        session_requirement: REQ_CONNECTED,
        operation_conflicts: OperationRequirement::None,
        confirmation: Confirmation::None,
        resource_cost: ResourceCost::LocalConstant,
        placements: &[Surface::Context, Surface::Toolbar, Surface::Palette],
        shortcut: None,
        ..CommandDescriptor::empty()
    },
    CommandDescriptor {
        id: "data.copy_raw",
        label_key: label("data.copy_raw"),
        description_key: "data.copy_raw.description",
        menu: Menu::Data,
        mutation_class: MutationClass::LocalState,
        targets: &[TargetType::GridCell, TargetType::Value],
        engine_capability: CapabilityRequirement::LocalOnly,
        session_requirement: REQ_CONNECTED,
        operation_conflicts: OperationRequirement::None,
        confirmation: Confirmation::None,
        resource_cost: ResourceCost::LocalConstant,
        placements: &[Surface::Context, Surface::Toolbar, Surface::Palette],
        shortcut: None,
        ..CommandDescriptor::empty()
    },
    CommandDescriptor {
        id: "data.copy_typed",
        label_key: label("data.copy_typed"),
        description_key: "data.copy_typed.description",
        menu: Menu::Data,
        mutation_class: MutationClass::LocalState,
        targets: &[
            TargetType::GridCell,
            TargetType::Document,
            TargetType::Value,
        ],
        engine_capability: CapabilityRequirement::LocalOnly,
        session_requirement: REQ_CONNECTED,
        operation_conflicts: OperationRequirement::None,
        confirmation: Confirmation::None,
        resource_cost: ResourceCost::LocalConstant,
        placements: &[Surface::Context, Surface::Palette],
        shortcut: None,
        ..CommandDescriptor::empty()
    },
    CommandDescriptor {
        id: "data.export_scope",
        label_key: label("data.export_scope"),
        description_key: "data.export_scope.description",
        menu: Menu::Data,
        mutation_class: MutationClass::Read,
        targets: &[
            TargetType::QueryResult,
            TargetType::Object,
            TargetType::GridCell,
            TargetType::Page,
        ],
        engine_capability: CapabilityRequirement::Verified,
        session_requirement: REQ_CONNECTED,
        operation_conflicts: OperationRequirement::None,
        confirmation: Confirmation::TypedTarget,
        resource_cost: ResourceCost::StreamingJob,
        placements: &[Surface::Toolbar, Surface::Context, Surface::Palette],
        shortcut: Some("Mod+Shift+E"),
        ..CommandDescriptor::empty()
    },
    // ---- View, navigation, and help ----
    CommandDescriptor {
        id: "view.command_palette",
        label_key: label("view.command_palette"),
        description_key: "view.command_palette.description",
        menu: Menu::View,
        mutation_class: MutationClass::LocalState,
        targets: TGT_APP,
        engine_capability: CapabilityRequirement::LocalOnly,
        session_requirement: REQ_LOCAL,
        operation_conflicts: OperationRequirement::None,
        confirmation: Confirmation::None,
        resource_cost: ResourceCost::LocalConstant,
        placements: &[Surface::Toolbar],
        shortcut: Some("Mod+K"),
        ..CommandDescriptor::empty()
    },
    CommandDescriptor {
        id: "view.focus_cycle",
        label_key: label("view.focus_cycle"),
        description_key: "view.focus_cycle.description",
        menu: Menu::View,
        mutation_class: MutationClass::LocalState,
        targets: TGT_APP,
        engine_capability: CapabilityRequirement::LocalOnly,
        session_requirement: REQ_LOCAL,
        operation_conflicts: OperationRequirement::None,
        confirmation: Confirmation::None,
        resource_cost: ResourceCost::LocalConstant,
        placements: &[],
        shortcut: Some("F6"),
        ..CommandDescriptor::empty()
    },
    CommandDescriptor {
        id: "view.context_menu",
        label_key: label("view.context_menu"),
        description_key: "view.context_menu.description",
        menu: Menu::View,
        mutation_class: MutationClass::LocalState,
        targets: &[
            TargetType::TreeBranch,
            TargetType::Object,
            TargetType::GridCell,
            TargetType::Document,
            TargetType::Editor,
        ],
        engine_capability: CapabilityRequirement::LocalOnly,
        session_requirement: REQ_LOCAL,
        operation_conflicts: OperationRequirement::None,
        confirmation: Confirmation::None,
        resource_cost: ResourceCost::LocalConstant,
        placements: &[],
        shortcut: Some("Shift+F10"),
        ..CommandDescriptor::empty()
    },
    CommandDescriptor {
        id: "view.toggle_navigator",
        label_key: label("view.toggle_navigator"),
        description_key: "view.toggle_navigator.description",
        menu: Menu::View,
        mutation_class: MutationClass::LocalState,
        targets: &[TargetType::Session],
        engine_capability: CapabilityRequirement::LocalOnly,
        session_requirement: REQ_LOCAL,
        operation_conflicts: OperationRequirement::None,
        confirmation: Confirmation::None,
        resource_cost: ResourceCost::LocalConstant,
        placements: &[Surface::Toolbar, Surface::Palette],
        shortcut: None,
        ..CommandDescriptor::empty()
    },
    CommandDescriptor {
        id: "view.toggle_inspector",
        label_key: label("view.toggle_inspector"),
        description_key: "view.toggle_inspector.description",
        menu: Menu::View,
        mutation_class: MutationClass::LocalState,
        targets: &[
            TargetType::GridCell,
            TargetType::Document,
            TargetType::Value,
        ],
        engine_capability: CapabilityRequirement::LocalOnly,
        session_requirement: REQ_LOCAL,
        operation_conflicts: OperationRequirement::None,
        confirmation: Confirmation::None,
        resource_cost: ResourceCost::LocalConstant,
        placements: &[Surface::Toolbar, Surface::Palette],
        shortcut: None,
        ..CommandDescriptor::empty()
    },
    CommandDescriptor {
        id: "view.toggle_activity",
        label_key: label("view.toggle_activity"),
        description_key: "view.toggle_activity.description",
        menu: Menu::View,
        mutation_class: MutationClass::LocalState,
        targets: &[TargetType::Session],
        engine_capability: CapabilityRequirement::LocalOnly,
        session_requirement: REQ_LOCAL,
        operation_conflicts: OperationRequirement::None,
        confirmation: Confirmation::None,
        resource_cost: ResourceCost::LocalConstant,
        placements: &[Surface::StatusBar, Surface::Palette],
        shortcut: None,
        ..CommandDescriptor::empty()
    },
    CommandDescriptor {
        id: "view.find",
        label_key: label("view.find"),
        description_key: "view.find.description",
        menu: Menu::View,
        mutation_class: MutationClass::LocalState,
        targets: &[
            TargetType::Editor,
            TargetType::QueryResult,
            TargetType::TreeBranch,
        ],
        engine_capability: CapabilityRequirement::LocalOnly,
        session_requirement: REQ_LOCAL,
        operation_conflicts: OperationRequirement::None,
        confirmation: Confirmation::None,
        resource_cost: ResourceCost::LocalConstant,
        placements: &[Surface::Toolbar],
        shortcut: Some("Mod+F"),
        ..CommandDescriptor::empty()
    },
    CommandDescriptor {
        id: "view.zoom_in",
        label_key: label("view.zoom_in"),
        description_key: "view.zoom_in.description",
        menu: Menu::View,
        mutation_class: MutationClass::LocalState,
        targets: TGT_APP,
        engine_capability: CapabilityRequirement::LocalOnly,
        session_requirement: REQ_LOCAL,
        operation_conflicts: OperationRequirement::None,
        confirmation: Confirmation::None,
        resource_cost: ResourceCost::LocalConstant,
        placements: &[],
        shortcut: None,
        ..CommandDescriptor::empty()
    },
    CommandDescriptor {
        id: "view.zoom_out",
        label_key: label("view.zoom_out"),
        description_key: "view.zoom_out.description",
        menu: Menu::View,
        mutation_class: MutationClass::LocalState,
        targets: TGT_APP,
        engine_capability: CapabilityRequirement::LocalOnly,
        session_requirement: REQ_LOCAL,
        operation_conflicts: OperationRequirement::None,
        confirmation: Confirmation::None,
        resource_cost: ResourceCost::LocalConstant,
        placements: &[],
        shortcut: None,
        ..CommandDescriptor::empty()
    },
    CommandDescriptor {
        id: "view.zoom_reset",
        label_key: label("view.zoom_reset"),
        description_key: "view.zoom_reset.description",
        menu: Menu::View,
        mutation_class: MutationClass::LocalState,
        targets: TGT_APP,
        engine_capability: CapabilityRequirement::LocalOnly,
        session_requirement: REQ_LOCAL,
        operation_conflicts: OperationRequirement::None,
        confirmation: Confirmation::None,
        resource_cost: ResourceCost::LocalConstant,
        placements: &[],
        shortcut: None,
        ..CommandDescriptor::empty()
    },
    CommandDescriptor {
        id: "view.reset_layout",
        label_key: label("view.reset_layout"),
        description_key: "view.reset_layout.description",
        menu: Menu::View,
        mutation_class: MutationClass::LocalState,
        targets: TGT_APP,
        engine_capability: CapabilityRequirement::LocalOnly,
        session_requirement: REQ_LOCAL,
        operation_conflicts: OperationRequirement::None,
        confirmation: Confirmation::None,
        resource_cost: ResourceCost::LocalConstant,
        placements: &[Surface::Palette],
        shortcut: None,
        ..CommandDescriptor::empty()
    },
    CommandDescriptor {
        id: "help.open_local",
        label_key: label("help.open_local"),
        description_key: "help.open_local.description",
        menu: Menu::Help,
        mutation_class: MutationClass::LocalState,
        targets: TGT_APP,
        engine_capability: CapabilityRequirement::LocalOnly,
        session_requirement: REQ_LOCAL,
        operation_conflicts: OperationRequirement::None,
        confirmation: Confirmation::None,
        resource_cost: ResourceCost::LocalConstant,
        placements: &[Surface::Palette, Surface::Home],
        shortcut: Some("F1"),
        ..CommandDescriptor::empty()
    },
    CommandDescriptor {
        id: "help.shortcuts",
        label_key: label("help.shortcuts"),
        description_key: "help.shortcuts.description",
        menu: Menu::Help,
        mutation_class: MutationClass::LocalState,
        targets: TGT_APP,
        engine_capability: CapabilityRequirement::LocalOnly,
        session_requirement: REQ_LOCAL,
        operation_conflicts: OperationRequirement::None,
        confirmation: Confirmation::None,
        resource_cost: ResourceCost::LocalConstant,
        placements: &[Surface::Palette],
        shortcut: None,
        ..CommandDescriptor::empty()
    },
    CommandDescriptor {
        id: "help.privacy",
        label_key: label("help.privacy"),
        description_key: "help.privacy.description",
        menu: Menu::Help,
        mutation_class: MutationClass::LocalState,
        targets: TGT_APP,
        engine_capability: CapabilityRequirement::LocalOnly,
        session_requirement: REQ_LOCAL,
        operation_conflicts: OperationRequirement::None,
        confirmation: Confirmation::None,
        resource_cost: ResourceCost::LocalConstant,
        placements: &[Surface::Palette],
        shortcut: None,
        ..CommandDescriptor::empty()
    },
    CommandDescriptor {
        id: "help.diagnostics",
        label_key: label("help.diagnostics"),
        description_key: "help.diagnostics.description",
        menu: Menu::Help,
        mutation_class: MutationClass::LocalState,
        targets: TGT_APP,
        engine_capability: CapabilityRequirement::LocalOnly,
        session_requirement: REQ_LOCAL,
        operation_conflicts: OperationRequirement::None,
        confirmation: Confirmation::None,
        resource_cost: ResourceCost::LocalConstant,
        placements: &[Surface::Palette],
        shortcut: None,
        ..CommandDescriptor::empty()
    },
    CommandDescriptor {
        id: "help.licenses_about",
        label_key: label("help.licenses_about"),
        description_key: "help.licenses_about.description",
        menu: Menu::Help,
        mutation_class: MutationClass::LocalState,
        targets: TGT_APP,
        engine_capability: CapabilityRequirement::LocalOnly,
        session_requirement: REQ_LOCAL,
        operation_conflicts: OperationRequirement::None,
        confirmation: Confirmation::None,
        resource_cost: ResourceCost::LocalConstant,
        placements: &[],
        shortcut: None,
        ..CommandDescriptor::empty()
    },
];

#[cfg(test)]
mod tests {
    //! Internal unit tests for the evaluator's per-gate branches. These reach
    //! the private `evaluate_descriptor` and the private `Enabled` constructor
    //! path, exercising mutation/capability/operation/connection classes that
    //! the MVP inventory does not all contain (e.g. Schema, AdminExternalIO,
    //! Unknown) so every branch is covered. The public-API coverage lives in
    //! `tests/commands.rs`.

    use super::*;

    /// Build a synthetic descriptor with chosen gate fields, all others safe.
    fn make(
        mutation_class: MutationClass,
        capability: CapabilityRequirement,
        session: SessionRequirement,
        operation: OperationRequirement,
    ) -> CommandDescriptor {
        CommandDescriptor {
            id: "test.synthetic",
            label_key: "test",
            description_key: "test",
            menu: Menu::Query,
            mutation_class,
            targets: &[],
            engine_capability: capability,
            session_requirement: session,
            operation_conflicts: operation,
            confirmation: Confirmation::None,
            resource_cost: ResourceCost::LocalConstant,
            placements: &[],
            shortcut: None,
            unavailable_reason: None,
            evidence: &[],
        }
    }

    fn ctx_connected_readonly_verified(idle: bool) -> CommandContext {
        CommandContext {
            connected: true,
            session_mode: SessionMode::ReadOnly,
            has_active_operation: !idle,
            capability_verified: true,
            target_type: None,
        }
    }

    fn ctx_connected_write_verified(idle: bool) -> CommandContext {
        CommandContext {
            session_mode: SessionMode::WriteEnabled,
            ..ctx_connected_readonly_verified(idle)
        }
    }

    fn ctx_disconnected() -> CommandContext {
        CommandContext {
            connected: false,
            ..ctx_connected_readonly_verified(true)
        }
    }

    #[test]
    fn unknown_mutation_class_always_disabled() {
        let d = make(
            MutationClass::Unknown,
            CapabilityRequirement::LocalOnly,
            REQ_LOCAL,
            OperationRequirement::None,
        );
        assert!(evaluate_descriptor(&d, &ctx_connected_write_verified(true)).is_disabled());
        assert!(evaluate_descriptor(&d, &ctx_connected_readonly_verified(true)).is_disabled());
    }

    #[test]
    fn schema_and_admin_blocked_in_readonly_enabled_in_write() {
        for class in [MutationClass::Schema, MutationClass::AdminExternalIO] {
            let d = make(
                class,
                CapabilityRequirement::Verified,
                REQ_CHANGES,
                OperationRequirement::None,
            );
            assert!(
                evaluate_descriptor(&d, &ctx_connected_readonly_verified(true)).is_disabled(),
                "read-only must block {class:?}"
            );
            assert!(
                evaluate_descriptor(&d, &ctx_connected_write_verified(true)).is_enabled(),
                "write session must allow {class:?}"
            );
        }
    }

    #[test]
    fn data_write_blocked_in_readonly_enabled_in_write() {
        let d = make(
            MutationClass::DataWrite,
            CapabilityRequirement::Verified,
            REQ_CHANGES,
            OperationRequirement::None,
        );
        assert!(evaluate_descriptor(&d, &ctx_connected_readonly_verified(true)).is_disabled());
        assert!(evaluate_descriptor(&d, &ctx_connected_write_verified(true)).is_enabled());
    }

    #[test]
    fn read_and_localstate_enabled_in_readonly() {
        for class in [MutationClass::Read, MutationClass::LocalState] {
            let d = make(
                class,
                CapabilityRequirement::Verified,
                REQ_CONNECTED,
                OperationRequirement::None,
            );
            assert!(
                evaluate_descriptor(&d, &ctx_connected_readonly_verified(true)).is_enabled(),
                "{class:?} should be enabled in read-only"
            );
        }
    }

    #[test]
    fn unverified_capability_disables_verified_command() {
        let d = make(
            MutationClass::Read,
            CapabilityRequirement::Verified,
            REQ_CONNECTED,
            OperationRequirement::None,
        );
        let ctx = CommandContext {
            capability_verified: false,
            ..ctx_connected_readonly_verified(true)
        };
        assert!(evaluate_descriptor(&d, &ctx).is_disabled());
    }

    #[test]
    fn local_only_command_ignores_capability_flag() {
        let d = make(
            MutationClass::Read,
            CapabilityRequirement::LocalOnly,
            REQ_LOCAL,
            OperationRequirement::None,
        );
        let ctx = CommandContext {
            capability_verified: false,
            ..ctx_connected_readonly_verified(true)
        };
        assert!(evaluate_descriptor(&d, &ctx).is_enabled());
    }

    #[test]
    fn connection_gate_blocks_when_disconnected() {
        let d = make(
            MutationClass::Read,
            CapabilityRequirement::Verified,
            REQ_CONNECTED,
            OperationRequirement::None,
        );
        assert!(evaluate_descriptor(&d, &ctx_disconnected()).is_disabled());
    }

    #[test]
    fn operation_requires_active_gate() {
        let d = make(
            MutationClass::LocalState,
            CapabilityRequirement::LocalOnly,
            REQ_CONNECTED,
            OperationRequirement::RequiresActive,
        );
        // No active operation -> disabled.
        assert!(evaluate_descriptor(&d, &ctx_connected_readonly_verified(true)).is_disabled());
        // Active operation -> enabled.
        assert!(evaluate_descriptor(&d, &ctx_connected_readonly_verified(false)).is_enabled());
    }

    #[test]
    fn operation_requires_idle_gate() {
        let d = make(
            MutationClass::Read,
            CapabilityRequirement::Verified,
            REQ_CONNECTED,
            OperationRequirement::RequiresIdle,
        );
        // Idle -> enabled.
        assert!(evaluate_descriptor(&d, &ctx_connected_readonly_verified(true)).is_enabled());
        // Active operation -> disabled.
        assert!(evaluate_descriptor(&d, &ctx_connected_readonly_verified(false)).is_disabled());
    }

    #[test]
    fn write_session_requirement_blocks_readonly() {
        let d = make(
            MutationClass::LocalState,
            CapabilityRequirement::Verified,
            REQ_CHANGES,
            OperationRequirement::None,
        );
        assert!(evaluate_descriptor(&d, &ctx_connected_readonly_verified(true)).is_disabled());
        assert!(evaluate_descriptor(&d, &ctx_connected_write_verified(true)).is_enabled());
    }

    #[test]
    fn default_descriptor_is_fail_closed() {
        // A descriptor with forgotten classification defaults to Unknown and is
        // disabled in every context.
        let d = CommandDescriptor::empty();
        assert_eq!(d.mutation_class, MutationClass::Unknown);
        assert!(evaluate_descriptor(&d, &ctx_connected_write_verified(true)).is_disabled());
    }

    #[test]
    fn reasons_are_safe_and_present_when_disabled() {
        let d = make(
            MutationClass::Read,
            CapabilityRequirement::Verified,
            REQ_CONNECTED,
            OperationRequirement::None,
        );
        let avail = evaluate_descriptor(&d, &ctx_disconnected());
        assert!(avail.is_disabled());
        let reason = avail.reason().expect("disabled has a reason");
        assert!(!reason.is_empty());
        // Reasons must never leak secrets/paths/identifiers (best-effort check).
        assert!(!reason.contains('/') && !reason.contains('\\'));
    }
}
