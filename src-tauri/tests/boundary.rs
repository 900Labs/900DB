//! Desktop boundary checks for permissions, content security, and data handling.
//!
//! Checks three trust boundaries.
//!
//! 1. **Renderer to native.** The verifier checks `tauri.conf.json` and
//!    `capabilities/default.json` against the command allowlist and content
//!    security policy. Fixtures exercise the rejection of a dangerous
//!    capability, a loose policy, and an updater block.
//! 2. **Native to renderer.** [`Envelope::validate`] rejects oversized result
//!    batches, and [`Supervisor`] drops events from a stale generation.
//! 3. **Database to renderer.** The policy disallows inline scripts, a value
//!    containing script markup stays tagged as text, and [`redact`] masks
//!    credentials in a synthetic URI.
//!
//! These tests inspect configuration and exercise native helpers without
//! launching a WebView or opening a database connection.

use db900db_connectors::{
    redact, DbValue, EngineId, Envelope, ErrorCategory, Row, DEFAULT_LIMITS, REDACTED_TOKEN,
};
use db900db_core::{
    ApplyOutcome, DropReason, Generation, OperationEvent, OperationLane, OperationState, Sequence,
    Supervisor,
};
use serde_json::Value;

// The REAL configs, embedded at compile time. A change to either file is
// re-evaluated by `real_config_is_accepted_by_verifier` on the next build.
const REAL_CONF: &str = include_str!("../tauri.conf.json");
const REAL_CAP: &str = include_str!("../capabilities/default.json");

// SYNTHETIC negative fixtures (RFC-2606 hosts / synthetic tokens only). Each
// isolates exactly one Renderer->native control so the rejection is attributable.
const LOOSE_CSP_CONF: &str = include_str!("fixtures/loose-csp.json");
const UPDATER_CONF: &str = include_str!("fixtures/updater-config.json");
const DANGEROUS_CAP: &str = include_str!("fixtures/dangerous-capability.json");

// ============================================================================
// Verifier: pure logic over parsed JSON. No I/O, no globals, reusable.
// ============================================================================

mod verifier {
    use std::collections::HashMap;

    use super::Value;

    /// One violated Renderer->native control. Tests assert the exact variant so
    /// a rejection is attributable to the property that was weakened.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum BoundaryViolation {
        /// A required CSP directive is absent.
        CspMissing(&'static str),
        /// `script-src` carries `'unsafe-eval'` or `'unsafe-inline'`.
        CspScriptSrcUnsafe(&'static str),
        /// `script-src` lacks `'self'`.
        CspScriptSrcNoSelf,
        /// `frame-ancestors` is not exactly `'none'`.
        CspFrameAncestorsNotNone,
        /// `default-src` lacks `'self'`.
        CspDefaultSrcNotSelf,
        /// `connect-src` lacks `'self'`.
        CspConnectSrcNoSelf,
        /// `connect-src` permits a wildcard/remote source.
        CspConnectSrcRemote(String),
        /// `app.withGlobalTauri` is not `false`.
        WithGlobalTauriNotFalse,
        /// `app.security.dangerousDisableAssetCspModification` is not `false`.
        DangerousDisableAssetCspModificationNotFalse,
        /// `app.security.freezePrototype` is not `true`.
        FreezePrototypeNotTrue,
        /// An updater/auto-update config block is present (MVP: none).
        UpdaterBlockPresent,
        /// A non-empty `plugins` object is present (MVP: none — no auto-update,
        /// telemetry, or any other plugin block). An empty `plugins: {}` is OK.
        PluginsBlockPresent,
        /// `build.devUrl` is not localhost.
        DevUrlNotLocalhost(String),
        /// A capability permission matches a forbidden prefix
        /// (`fs:`/`shell:`/`http:`/`process:`/`dialog:`/`core:webview`).
        ForbiddenPermission(String),
        /// A capability permission is not in the safe allowlist.
        PermissionNotAllowlisted(String),
        /// A capability does not target exactly the `main` window (SPRINT-024
        /// H1: the runtime-created help window must hold ZERO capabilities AND
        /// no command grants — no capability may name it or widen the list).
        CapabilityWindowsNotMain(Vec<String>),
    }

    /// The ONLY capability permissions the renderer may hold. Since SPRINT-024
    /// (H1) this is exactly the GENERATED `allow-<command>` permission per
    /// registered custom command (`build.rs` lists them via
    /// `tauri_build::AppManifest::commands`; `tauri-utils` slugifies
    /// snake_case command names with hyphens). The plugin permission
    /// list stays EMPTY: no `fs:`/`shell:`/`http:`/`process:`/`dialog:`/`core:*`
    /// grant exists, and the help window holds no capability at all (the
    /// capability file targets `windows: ["main"]` only).
    const SAFE_PERMISSIONS: &[&str] = &[
        "allow-connect-sqlite",
        "allow-discover",
        "allow-describe-object",
        "allow-execute-query",
        "allow-start-query",
        "allow-next-batch",
        "allow-browse-page",
        "allow-cancel-operation",
        "allow-export-query",
        "allow-help-open",
        "allow-review-statement",
        "allow-request-change-session",
        "allow-leave-change-session",
        "allow-execute-mutation",
        "allow-close-session",
        "allow-get-all-preferences",
        "allow-set-preference",
        "allow-save-draft",
        "allow-load-draft",
        "allow-list-history",
        "allow-clear-history",
        "allow-watch-draft-shutdown",
        "allow-resolve-draft-shutdown",
    ];

    /// The custom `#[tauri::command]` handlers registered in `main.rs` via
    /// `generate_handler!`.
    ///
    /// Since SPRINT-024 (H1) this inventory is ACL-ENFORCED: `build.rs` lists
    /// the same commands in the app manifest (`AppManifest::commands`), the
    /// capability file grants the main window exactly the generated
    /// `allow-<command>` permissions, and the Tauri 2 runtime refuses any custom
    /// command invoke from a window whose capability set does not grant it (the
    /// help window can invoke NOTHING). Tests assert this list matches the
    /// actual registrations AND the build.rs manifest so a command cannot be
    /// added or removed silently. The safety of each command additionally rests
    /// on the app-core invariants it delegates to (read-only enforcement, the
    /// native mutation gate, result limits, and redaction), exercised in
    /// `tests/app_connect.rs`, `tests/app_query.rs`, `tests/app_export.rs`, and
    /// `tests/app_mutation.rs`.
    pub const REGISTERED_COMMANDS: &[&str] = &[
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
    ];

    /// Tauri generates `core:default` from its built-in plugin list.
    /// Keep this expectation independent of the generated manifest.
    /// The verifier expands bundled defaults so `core:default` cannot bypass
    /// the forbidden-prefix list.
    const CORE_DEFAULT_EXPANSION: &[&str] = &[
        "core:path:default",
        "core:event:default",
        "core:window:default",
        "core:webview:default",
        "core:app:default",
        "core:image:default",
        "core:resources:default",
        "core:menu:default",
        "core:tray:default",
    ];

    /// Permission prefixes that reach shell/fs/network/process/clipboard and so
    /// MUST NOT appear in any renderer capability. Prefix-matched so a future
    /// `fs:allow-read-text-file` or `shell:allow-execute` is still caught.
    /// Also matched against *expanded* `*:default` sets (see [`expand_permission`]).
    const FORBIDDEN_PERMISSION_PREFIXES: &[&str] = &[
        "fs:",
        "shell:",
        "http:",
        "process:",
        "dialog:",
        // Raw webview/event sinks let the renderer forge/affect native state.
        "core:webview",
        "core:event",
        "core:resources",
        "core:app",
    ];

    /// CSP sources that would widen `connect-src` beyond same-origin and permit
    /// unrequested network egress.
    const REMOTE_CONNECT_SOURCES: &[&str] = &[
        "*", "https:", "http:", "ws:", "wss:", "ftp:", "file:", "data:",
    ];

    /// Parse a CSP header string into `directive -> [sources]`.
    pub fn parse_csp(csp: &str) -> HashMap<&str, Vec<&str>> {
        let mut map = HashMap::new();
        for directive in csp.split(';') {
            let mut parts = directive.split_whitespace();
            let Some(name) = parts.next() else {
                continue;
            };
            let sources: Vec<&str> = parts.collect();
            map.insert(name, sources);
        }
        map
    }

    /// True iff `script-src` sources permit inline script (`'unsafe-inline'`).
    /// Used to prove an inline `<script>` payload in a `DbValue::Text` cannot
    /// execute under the real policy.
    pub fn script_src_allows_inline(sources: &[&str]) -> bool {
        sources.contains(&"'unsafe-inline'")
    }

    /// Verify the Renderer->native controls over parsed config + capability JSON.
    pub fn verify_boundary(conf: &Value, cap: &Value) -> Result<(), BoundaryViolation> {
        verify_conf(conf)?;
        verify_cap(cap)?;
        Ok(())
    }

    fn verify_conf(conf: &Value) -> Result<(), BoundaryViolation> {
        let app = conf
            .get("app")
            .ok_or(BoundaryViolation::CspMissing("app"))?;

        // withGlobalTauri must be false (no global `__TAURI__` injection).
        if app.get("withGlobalTauri").and_then(Value::as_bool) != Some(false) {
            return Err(BoundaryViolation::WithGlobalTauriNotFalse);
        }

        let security = app
            .get("security")
            .ok_or(BoundaryViolation::CspMissing("app.security"))?;

        // dangerousDisableAssetCspModification must be false (CSP not bypassed).
        if security
            .get("dangerousDisableAssetCspModification")
            .and_then(Value::as_bool)
            != Some(false)
        {
            return Err(BoundaryViolation::DangerousDisableAssetCspModificationNotFalse);
        }

        // freezePrototype must be true (prototype-pollution / XSS hardening).
        if security.get("freezePrototype").and_then(Value::as_bool) != Some(true) {
            return Err(BoundaryViolation::FreezePrototypeNotTrue);
        }

        let csp = security
            .get("csp")
            .and_then(Value::as_str)
            .ok_or(BoundaryViolation::CspMissing("app.security.csp"))?;
        verify_csp(csp)?;

        // devUrl must be localhost-only (no remote dev origin).
        let dev_url = conf
            .get("build")
            .and_then(|b| b.get("devUrl"))
            .and_then(Value::as_str)
            .ok_or(BoundaryViolation::CspMissing("build.devUrl"))?;
        if !is_localhost(dev_url) {
            return Err(BoundaryViolation::DevUrlNotLocalhost(dev_url.to_string()));
        }

        // No updater / auto-update block. Tauri 2 nests it under plugins.updater;
        // a top-level `updater` is rejected defensively too.
        if conf.get("plugins").and_then(|p| p.get("updater")).is_some()
            || conf.get("updater").is_some()
        {
            return Err(BoundaryViolation::UpdaterBlockPresent);
        }

        // No plugins block at all. The sprint contract forbids ANY non-empty
        // plugins object (no auto-update, no telemetry plugin, no other plugin),
        // so a non-updater block like `{"plugins":{"telemetry":{}}}` must also be
        // rejected. An empty `plugins: {}` carries no plugin and is accepted.
        let has_nonempty_plugins = conf
            .get("plugins")
            .and_then(Value::as_object)
            .map(|m| !m.is_empty())
            .unwrap_or(false);
        if has_nonempty_plugins {
            return Err(BoundaryViolation::PluginsBlockPresent);
        }

        Ok(())
    }

    fn verify_csp(csp: &str) -> Result<(), BoundaryViolation> {
        let directives = parse_csp(csp);

        // script-src 'self' (NO 'unsafe-eval' / 'unsafe-inline').
        let script_src = directives
            .get("script-src")
            .ok_or(BoundaryViolation::CspMissing("script-src"))?;
        if !script_src.contains(&"'self'") {
            return Err(BoundaryViolation::CspScriptSrcNoSelf);
        }
        for &src in script_src {
            if src == "'unsafe-eval'" {
                return Err(BoundaryViolation::CspScriptSrcUnsafe("'unsafe-eval'"));
            }
            if src == "'unsafe-inline'" {
                return Err(BoundaryViolation::CspScriptSrcUnsafe("'unsafe-inline'"));
            }
        }

        // frame-ancestors 'none' (no framing / clickjacking).
        let frame_ancestors = directives
            .get("frame-ancestors")
            .ok_or(BoundaryViolation::CspMissing("frame-ancestors"))?;
        if frame_ancestors != &vec!["'none'"] {
            return Err(BoundaryViolation::CspFrameAncestorsNotNone);
        }

        // default-src 'self'.
        let default_src = directives
            .get("default-src")
            .ok_or(BoundaryViolation::CspMissing("default-src"))?;
        if !default_src.contains(&"'self'") {
            return Err(BoundaryViolation::CspDefaultSrcNotSelf);
        }

        // connect-src 'self' with no wildcard/remote source (no egress).
        let connect_src = directives
            .get("connect-src")
            .ok_or(BoundaryViolation::CspMissing("connect-src"))?;
        if !connect_src.contains(&"'self'") {
            return Err(BoundaryViolation::CspConnectSrcNoSelf);
        }
        for &src in connect_src {
            if REMOTE_CONNECT_SOURCES.contains(&src) {
                return Err(BoundaryViolation::CspConnectSrcRemote(src.to_string()));
            }
        }

        // NOTE (accepted P3 exception from M0-02): style-src 'unsafe-inline' is
        // intentionally permitted because Svelte scoped styles rely on it. The
        // threat-model control is SCRIPT-src specifically (script injection),
        // checked above. Style-src is deliberately NOT asserted here.
        Ok(())
    }

    /// Expand a capability permission identifier. `core:default` becomes the
    /// Tauri core plugin default sets. Every other name is a single item.
    fn expand_permission(name: &str) -> Vec<&str> {
        if name == "core:default" {
            CORE_DEFAULT_EXPANSION.to_vec()
        } else {
            vec![name]
        }
    }

    #[test]
    fn core_default_expansion_matches_the_installed_tauri_build() {
        let manifests = super::read_gen_schema("acl-manifests.json");
        let mut generated: Vec<_> = manifests["core"]["default_permission"]["permissions"]
            .as_array()
            .expect("generated core:default permission list")
            .iter()
            .map(|value| value.as_str().expect("permission identifier"))
            .collect();
        let mut expected = expand_permission("core:default");
        generated.sort_unstable();
        expected.sort_unstable();
        assert_eq!(generated, expected, "review Tauri's default permissions");
    }

    fn is_forbidden(name: &str) -> bool {
        FORBIDDEN_PERMISSION_PREFIXES
            .iter()
            .any(|prefix| name.starts_with(prefix))
    }

    fn verify_cap(cap: &Value) -> Result<(), BoundaryViolation> {
        // SPRINT-024 H1: a capability must target EXACTLY the main window.
        // The help window is created at runtime and must hold ZERO
        // capabilities AND no command grants — any wider window list (or a
        // second capability file naming `help`) is a violation. Deny by
        // default: no wildcard (`*`) either.
        let windows: Vec<String> = cap
            .get("windows")
            .and_then(Value::as_array)
            .map(|ws| {
                ws.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        if windows != vec!["main".to_string()] {
            return Err(BoundaryViolation::CapabilityWindowsNotMain(windows));
        }
        let perms = cap
            .get("permissions")
            .and_then(Value::as_array)
            .ok_or(BoundaryViolation::CspMissing("permissions"))?;
        for p in perms {
            let Some(name) = p.as_str() else {
                return Err(BoundaryViolation::PermissionNotAllowlisted(
                    "<non-string>".into(),
                ));
            };
            // Raw identifier first so `shell:execute` is attributed to `shell:`.
            if is_forbidden(name) {
                return Err(BoundaryViolation::ForbiddenPermission(name.to_string()));
            }
            let expanded = expand_permission(name);
            // Scan the whole expansion for forbidden prefixes before allowlist
            // so `core:default` is rejected as `core:event:default`, not as the
            // first non-allowlisted sibling (`core:path:default`).
            for item in &expanded {
                if is_forbidden(item) {
                    return Err(BoundaryViolation::ForbiddenPermission((*item).to_string()));
                }
            }
            for item in &expanded {
                if !SAFE_PERMISSIONS.contains(item) {
                    return Err(BoundaryViolation::PermissionNotAllowlisted(
                        (*item).to_string(),
                    ));
                }
            }
        }
        Ok(())
    }

    fn is_localhost(url: &str) -> bool {
        let rest = url
            .strip_prefix("http://")
            .or_else(|| url.strip_prefix("https://"))
            .unwrap_or("");
        let host = rest.split(['/']).next().unwrap_or(rest);
        let host = host.rsplit_once(':').map(|(h, _)| h).unwrap_or(host);
        host == "localhost" || host == "127.0.0.1" || host == "::1"
    }
}

use verifier::{parse_csp, script_src_allows_inline, verify_boundary, BoundaryViolation};

// ============================================================================
// Boundary 1: Renderer -> native. The REAL config is accepted; dangerous
// variants are rejected. Each test isolates one control.
// ============================================================================

fn parse(text: &str) -> Value {
    serde_json::from_str(text).expect("fixture/config JSON must parse")
}

#[test]
fn real_config_is_accepted_by_verifier() {
    // The real tauri.conf.json + capabilities/default.json pass every
    // Renderer->native control. This is the positive anchor for discrimination.
    let result = verify_boundary(&parse(REAL_CONF), &parse(REAL_CAP));
    assert!(
        result.is_ok(),
        "real config must satisfy the boundary verifier: {result:?}"
    );
}

#[test]
fn desktop_bundle_formats_stay_explicit_across_cli_updates() {
    // Tauri 2.13 expanded "all" to include Pacman. A CLI upgrade should
    // never silently opt the application into an additional package format.
    let conf = parse(REAL_CONF);
    let mut formats: Vec<_> = conf["bundle"]["targets"]
        .as_array()
        .expect("list the intended desktop formats explicitly")
        .iter()
        .map(|format| format.as_str().expect("bundle format"))
        .collect();
    formats.sort_unstable();
    assert_eq!(
        formats,
        ["app", "appimage", "deb", "dmg", "msi", "nsis", "rpm"]
    );
}

#[test]
fn desktop_asset_protocol_stays_disabled() {
    // The local WebView needs no asset:// access to files. On Linux this
    // protocol would also make Tauri's GStreamer media plugin available.
    // Let Tauri handle defaults and aliases such as `asset-protocol`.
    let conf: tauri::Config = serde_json::from_str(REAL_CONF).expect("valid Tauri config");
    assert!(!conf.app.security.asset_protocol.enable);
}

#[test]
fn verifier_rejects_dangerous_capability_shell() {
    // SYNTHETIC fixture: capabilities grant `shell:execute` -> the renderer
    // could reach a native shell. Must be rejected with ForbiddenPermission.
    let err = verify_boundary(&parse(REAL_CONF), &parse(DANGEROUS_CAP)).unwrap_err();
    assert_eq!(
        err,
        BoundaryViolation::ForbiddenPermission("shell:execute".into())
    );
}

#[test]
fn verifier_rejects_core_default_bundle_via_expansion() {
    // `core:default` is not itself a forbidden prefix, but it expands to
    // `core:event:default` (and webview/app/resources) which the prefix list
    // forbids. A verifier that only string-matched `core:default` as safe
    // would accept this.
    let cap = parse(r#"{"windows":["main"],"permissions":["core:default"]}"#);
    let err = verify_boundary(&parse(REAL_CONF), &cap).unwrap_err();
    assert_eq!(
        err,
        BoundaryViolation::ForbiddenPermission("core:event:default".into())
    );
}

#[test]
fn verifier_rejects_forbidden_permission_prefixes() {
    // Discrimination sweep: every forbidden prefix is rejected on its own,
    // regardless of what else is granted. Constructed in-test so each prefix is
    // an independent, attributable rejection.
    for forbidden in [
        "fs:read",
        "fs:allow-read-text-file",
        "shell:execute",
        "http:default",
        "process:default",
        "dialog:default",
        "core:webview:default",
        "core:event:default",
    ] {
        let cap = parse(&format!(
            r#"{{"windows":["main"],"permissions":["{forbidden}"]}}"#
        ));
        let err = verify_boundary(&parse(REAL_CONF), &cap).unwrap_err();
        assert!(
            matches!(err, BoundaryViolation::ForbiddenPermission(ref p) if p == forbidden),
            "expected ForbiddenPermission({forbidden}), got {err:?}"
        );
    }
}

#[test]
fn verifier_rejects_permission_not_in_allowlist() {
    // Even a non-forbidden permission that is simply not on the allowlist is
    // rejected (deny-by-default, not allow-by-default).
    let cap = parse(r#"{"windows":["main"],"permissions":["core:something-new"]}"#);
    let err = verify_boundary(&parse(REAL_CONF), &cap).unwrap_err();
    assert_eq!(
        err,
        BoundaryViolation::PermissionNotAllowlisted("core:something-new".into())
    );
}

#[test]
fn verifier_rejects_loose_csp_unsafe_eval() {
    // SYNTHETIC fixture: script-src carries 'unsafe-eval' -> arbitrary JS
    // evaluation. Must be rejected (script-injection control).
    let err = verify_boundary(&parse(LOOSE_CSP_CONF), &parse(REAL_CAP)).unwrap_err();
    assert_eq!(err, BoundaryViolation::CspScriptSrcUnsafe("'unsafe-eval'"));
}

#[test]
fn verifier_rejects_inline_script_csp() {
    // Constructed in-test: script-src 'unsafe-inline' is rejected too.
    let mut conf = parse(REAL_CONF);
    conf["app"]["security"]["csp"] =
        "default-src 'self'; script-src 'self' 'unsafe-inline'; connect-src 'self'; \
         frame-ancestors 'none'"
            .into();
    let err = verify_boundary(&conf, &parse(REAL_CAP)).unwrap_err();
    assert_eq!(
        err,
        BoundaryViolation::CspScriptSrcUnsafe("'unsafe-inline'")
    );
}

#[test]
fn verifier_rejects_updater_block() {
    // SYNTHETIC fixture: plugins.updater present -> auto-update path. MVP has
    // no updater; must be rejected.
    let err = verify_boundary(&parse(UPDATER_CONF), &parse(REAL_CAP)).unwrap_err();
    assert_eq!(err, BoundaryViolation::UpdaterBlockPresent);
}

#[test]
fn verifier_rejects_non_updater_plugins_block() {
    // P2 remediation (discriminating): a NON-UPDATER plugins block (e.g. a
    // telemetry plugin) must be rejected too — not only plugins.updater. The
    // sprint contract forbids ANY non-empty plugins block (no auto-update, no
    // telemetry plugin). Constructed in-test on the real config: the ONLY change
    // is a non-empty plugins object with NO updater key, so the rejection is
    // attributable solely to the new check.
    let mut conf = parse(REAL_CONF);
    conf["plugins"] = parse(r#"{"telemetry": {}}"#);
    let err = verify_boundary(&conf, &parse(REAL_CAP)).unwrap_err();
    assert_eq!(err, BoundaryViolation::PluginsBlockPresent);

    // Discrimination (other direction): an EMPTY plugins object configures no
    // plugin, so it is still accepted — the check targets non-empty blocks, not
    // the bare key (an overly-broad fix that rejected `plugins: {}` would fail
    // here, and a fix that accepted `{"plugins":{"telemetry":{}}}` would fail
    // the assert_eq above).
    let mut conf = parse(REAL_CONF);
    conf["plugins"] = parse("{}");
    verify_boundary(&conf, &parse(REAL_CAP)).expect("empty plugins object is accepted");
}

#[test]
fn verifier_rejects_remote_connect_src() {
    // Constructed in-test: connect-src widened to https: -> unrequested egress.
    let mut conf = parse(REAL_CONF);
    conf["app"]["security"]["csp"] =
        "default-src 'self'; script-src 'self'; connect-src 'self' https:; \
         frame-ancestors 'none'"
            .into();
    let err = verify_boundary(&conf, &parse(REAL_CAP)).unwrap_err();
    assert_eq!(err, BoundaryViolation::CspConnectSrcRemote("https:".into()));
}

#[test]
fn verifier_rejects_remote_dev_url() {
    // Constructed in-test: devUrl points off-host -> remote dev origin.
    let mut conf = parse(REAL_CONF);
    conf["build"]["devUrl"] = "https://host.invalid:1420".into();
    let err = verify_boundary(&conf, &parse(REAL_CAP)).unwrap_err();
    assert_eq!(
        err,
        BoundaryViolation::DevUrlNotLocalhost("https://host.invalid:1420".into())
    );
}

#[test]
fn verifier_rejects_with_global_tauri_true() {
    let mut conf = parse(REAL_CONF);
    conf["app"]["withGlobalTauri"] = true.into();
    let err = verify_boundary(&conf, &parse(REAL_CAP)).unwrap_err();
    assert_eq!(err, BoundaryViolation::WithGlobalTauriNotFalse);
}

#[test]
fn verifier_rejects_freeze_prototype_false() {
    let mut conf = parse(REAL_CONF);
    conf["app"]["security"]["freezePrototype"] = false.into();
    let err = verify_boundary(&conf, &parse(REAL_CAP)).unwrap_err();
    assert_eq!(err, BoundaryViolation::FreezePrototypeNotTrue);
}

#[test]
fn verifier_rejects_dangerous_disable_csp_modification() {
    let mut conf = parse(REAL_CONF);
    conf["app"]["security"]["dangerousDisableAssetCspModification"] = true.into();
    let err = verify_boundary(&conf, &parse(REAL_CAP)).unwrap_err();
    assert_eq!(
        err,
        BoundaryViolation::DangerousDisableAssetCspModificationNotFalse
    );
}

#[test]
fn real_capability_grants_exactly_the_generated_command_allowlist() {
    // SPRINT-024 H1: the live capability targets the main window and grants
    // EXACTLY the generated allow-<command> permission per registered custom
    // command — nothing more (no plugin permission sneaks in), nothing less
    // (the renderer keeps its full app-command surface). Discriminating: any
    // extra or missing entry fails this.
    let cap = parse(REAL_CAP);
    let perms: Vec<&str> = cap
        .get("permissions")
        .and_then(Value::as_array)
        .expect("permissions array")
        .iter()
        .map(Value::as_str)
        .map(Option::unwrap)
        .collect();
    let expected: Vec<&str> = verifier::REGISTERED_COMMANDS
        .iter()
        .map(|c| command_allow_permission(c))
        .collect();
    assert_eq!(perms, expected);
}

#[test]
fn real_capability_targets_only_the_main_window() {
    // SPRINT-020 drift guard, sharpened in SPRINT-024 (H1): the help webview
    // window is created at RUNTIME and holds ZERO capabilities AND no command
    // grants — `capabilities/default.json` must keep targeting exactly
    // `windows: ["main"]`. Runtime windows receive no capability unless a
    // capability file names their label, so pinning the window list proves
    // the help window can never silently gain fs/shell/http/event or COMMAND
    // scope. Adding any window label or widening this array fails here (and
    // in the verifier's CapabilityWindowsNotMain check).
    let cap = parse(REAL_CAP);
    let windows: Vec<&str> = cap
        .get("windows")
        .and_then(Value::as_array)
        .expect("windows array")
        .iter()
        .map(Value::as_str)
        .map(Option::unwrap)
        .collect();
    assert_eq!(
        windows,
        vec!["main"],
        "capabilities must target ONLY the main window (help window holds zero \
         capabilities AND no command grants)"
    );
}

#[test]
fn verifier_rejects_a_capability_granting_the_help_window() {
    // SPRINT-024 H1 negative fixture: a capability that names the `help`
    // window (or any window besides main — including wildcards) is rejected,
    // so the help webview can never gain command scope. Constructed in-test
    // on the otherwise-real capability so the rejection is attributable
    // solely to the window list.
    for windows in [r#"["help"]"#, r#"["main","help"]"#, r#"["*"]"#, "[]"] {
        let mut cap = parse(REAL_CAP);
        cap["windows"] = parse(windows);
        let err = verify_boundary(&parse(REAL_CONF), &cap).unwrap_err();
        assert!(
            matches!(err, BoundaryViolation::CapabilityWindowsNotMain(_)),
            "expected CapabilityWindowsNotMain for windows={windows}, got {err:?}"
        );
    }
}

#[test]
fn registered_command_surface_is_documented_and_matches() {
    // The custom `#[tauri::command]` handlers registered in main.rs are
    // ACL-gated since SPRINT-024 (H1). This test pins the documented surface
    // so a new command cannot be added without updating this snapshot. It
    // mirrors the exact set wired in main.rs's `generate_handler!` AND the
    // app-manifest list in build.rs (both must stay in lockstep).
    let expected: &[&str] = &[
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
    ];
    assert_eq!(
        verifier::REGISTERED_COMMANDS,
        expected,
        "the documented command surface must match the actual registrations"
    );

    // The build.rs app manifest must list exactly the same commands (the
    // ACL generation source of truth). A drift here means the runtime ACL
    // and the inventory disagree.
    let main = include_str!("../src/main.rs");
    let handlers = main
        .split_once("tauri::generate_handler![")
        .unwrap()
        .1
        .split_once(']')
        .unwrap()
        .0;
    let registered: Vec<_> = handlers
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.rsplit("::").next().unwrap())
        .collect();
    assert_eq!(registered, expected, "the native handler inventory drifted");
    let build_script = include_str!("../build.rs");
    for command in expected {
        let quoted = format!("\"{command}\"");
        assert!(
            build_script.contains(&quoted),
            "build.rs app manifest must list the registered command {command}"
        );
    }
    assert!(
        !build_script.contains("\"pick_save_path\""),
        "pick_save_path was removed from the surface (SPRINT-024 H2); it must not return"
    );
    assert!(
        !build_script.contains("\"pick_file\""),
        "pick_file was removed: connect opens the native dialog itself"
    );
}

/// The generated permission identifier for an app command: tauri-utils
/// slugifies the snake_case name with hyphens (`export_query` ->
/// `allow-export-query`) in `autogenerate_command_permissions`.
fn command_allow_permission(command: &str) -> &str {
    match command {
        "connect_sqlite" => "allow-connect-sqlite",
        "discover" => "allow-discover",
        "describe_object" => "allow-describe-object",
        "execute_query" => "allow-execute-query",
        "start_query" => "allow-start-query",
        "next_batch" => "allow-next-batch",
        "browse_page" => "allow-browse-page",
        "cancel_operation" => "allow-cancel-operation",
        "export_query" => "allow-export-query",
        // pick_file was removed: connect is native-dialog-only.
        "help_open" => "allow-help-open",
        "review_statement" => "allow-review-statement",
        "request_change_session" => "allow-request-change-session",
        "leave_change_session" => "allow-leave-change-session",
        "execute_mutation" => "allow-execute-mutation",
        "close_session" => "allow-close-session",
        "get_all_preferences" => "allow-get-all-preferences",
        "set_preference" => "allow-set-preference",
        "save_draft" => "allow-save-draft",
        "load_draft" => "allow-load-draft",
        "list_history" => "allow-list-history",
        "clear_history" => "allow-clear-history",
        "watch_draft_shutdown" => "allow-watch-draft-shutdown",
        "resolve_draft_shutdown" => "allow-resolve-draft-shutdown",
        other => panic!("unmapped command {other}; update the slug table"),
    }
}

/// The generated deny-permission identifier for an app command (the deny
/// counterpart tauri-build autogenerates per command; granted to no one).
fn command_deny_permission(command: &str) -> &str {
    match command {
        "connect_sqlite" => "deny-connect-sqlite",
        "discover" => "deny-discover",
        "describe_object" => "deny-describe-object",
        "execute_query" => "deny-execute-query",
        "start_query" => "deny-start-query",
        "next_batch" => "deny-next-batch",
        "browse_page" => "deny-browse-page",
        "cancel_operation" => "deny-cancel-operation",
        "export_query" => "deny-export-query",
        // pick_file was removed: connect is native-dialog-only.
        "help_open" => "deny-help-open",
        "review_statement" => "deny-review-statement",
        "request_change_session" => "deny-request-change-session",
        "leave_change_session" => "deny-leave-change-session",
        "execute_mutation" => "deny-execute-mutation",
        "close_session" => "deny-close-session",
        "get_all_preferences" => "deny-get-all-preferences",
        "set_preference" => "deny-set-preference",
        "save_draft" => "deny-save-draft",
        "load_draft" => "deny-load-draft",
        "list_history" => "deny-list-history",
        "clear_history" => "deny-clear-history",
        "watch_draft_shutdown" => "deny-watch-draft-shutdown",
        "resolve_draft_shutdown" => "deny-resolve-draft-shutdown",
        other => panic!("unmapped command {other}; update the slug table"),
    }
}

// ============================================================================
// SPRINT-024 H1: post-build ACL state in gen/schemas (generated by build.rs
// from the app manifest; the folder is gitignored and regenerated on every
// build, so these assertions run against the LIVE generated artifacts —
// against a bare `tauri_build::build()` tree (no app manifest) the
// `__app-acl__` manifest is absent and every test below fails).
// ============================================================================

fn read_gen_schema(name: &str) -> Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("gen/schemas")
        .join(name);
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("generated ACL artifact {name} must exist after build: {e}"));
    serde_json::from_str(&text).expect("generated ACL artifact must parse as JSON")
}

#[test]
fn generated_acl_manifest_declares_every_command_permission() {
    // The app ACL manifest (`__app-acl__`) exists and declares exactly the
    // allow/deny permission pair per registered command. On the pre-sprint
    // tree (bare build, no manifest) this key is absent and the test fails.
    let manifests = read_gen_schema("acl-manifests.json");
    let app = manifests
        .get("__app-acl__")
        .expect("the app ACL manifest must exist (build.rs AppManifest)");
    let mut permissions: Vec<&str> = app
        .get("permissions")
        .and_then(Value::as_object)
        .expect("permissions object")
        .keys()
        .map(String::as_str)
        .collect();
    let mut expected: Vec<&str> = Vec::new();
    for command in verifier::REGISTERED_COMMANDS {
        expected.push(command_allow_permission(command));
    }
    for command in verifier::REGISTERED_COMMANDS {
        expected.push(command_deny_permission(command));
    }
    permissions.sort_unstable();
    expected.sort_unstable();
    assert_eq!(permissions, expected);
}

#[test]
fn generated_capabilities_grant_only_the_main_window() {
    // The generated capability state shows every capability targeting ONLY
    // the main window with exactly the generated allow-list — no capability
    // anywhere grants the help window anything.
    let caps = read_gen_schema("capabilities.json");
    let caps = caps
        .as_object()
        .expect("capabilities.json is a map of capability files");
    assert!(!caps.is_empty(), "at least the default capability exists");
    for (name, cap) in caps {
        let windows: Vec<&str> = cap
            .get("windows")
            .and_then(Value::as_array)
            .expect("windows array")
            .iter()
            .map(Value::as_str)
            .map(Option::unwrap)
            .collect();
        assert_eq!(
            windows,
            vec!["main"],
            "generated capability {name} must target only the main window"
        );
        let perms: Vec<&str> = cap
            .get("permissions")
            .and_then(Value::as_array)
            .expect("permissions array")
            .iter()
            .map(Value::as_str)
            .map(Option::unwrap)
            .collect();
        let expected: Vec<&str> = verifier::REGISTERED_COMMANDS
            .iter()
            .map(|c| command_allow_permission(c))
            .collect();
        assert_eq!(
            perms, expected,
            "generated capability {name} grants exactly the command allow-list"
        );
    }
}

// ============================================================================
// SPRINT-024 H2/H4: source-level drift guards on the command layer.
// ============================================================================

const COMMANDS_SOURCE: &str = include_str!("../src/commands.rs");
const APP_SOURCE: &str = include_str!("../src/app.rs");

#[test]
fn no_ipc_surface_accepts_a_filesystem_path_or_pick_save_path() {
    // H2 compile-level negative fixture, enforced as a source drift guard:
    // the command layer has no `pick_save_path` command and no `target_path`
    // parameter — the export target is chosen ONLY by the native save dialog
    // inside the app core (whose own export_query signature has no path).
    assert!(
        !COMMANDS_SOURCE.contains("pick_save_path"),
        "pick_save_path must not return to the IPC surface"
    );
    assert!(
        !COMMANDS_SOURCE.contains("target_path"),
        "no IPC command may accept a target path"
    );
    assert!(
        APP_SOURCE.contains("pub fn export_query"),
        "export_query must live on the app core behind the command"
    );
}

#[test]
fn confirmation_hooks_are_not_reachable_from_the_ipc_surface() {
    // H4 inventory proof: the hook injection (`with_hooks`) is test-only
    // Rust-side state, compiled out of the shipped binary (`#[cfg(test)]`).
    // The command layer never constructs, holds, or passes a hook, and the
    // only non-test constructor reference allowed in main.rs is the cfg(test)
    // unit module — no renderer-reachable path can swap the native dialogs.
    assert!(
        !COMMANDS_SOURCE.contains("with_hooks"),
        "the IPC command layer must never inject hooks"
    );
    let main_source = include_str!("../src/main.rs");
    let cfg_test_at = main_source
        .find("#[cfg(test)]")
        .expect("main.rs carries the cfg(test) unit module");
    for (offset, line) in main_source.lines().enumerate() {
        let _ = offset;
        if line.contains("with_hooks") {
            let at = main_source.find(line).expect("line occurs in source");
            assert!(
                at > cfg_test_at,
                "with_hooks must only be referenced from cfg(test) code: {line:?}"
            );
        }
    }
}

// ============================================================================
// SPRINT-026: source-level drift guards on the persistence surface.
// ============================================================================

#[test]
fn no_ipc_surface_can_append_history_or_reach_a_store_path() {
    // SPRINT-026 negative inventory: executed-statement history is recorded
    // NATIVELY on the execute paths only — there is no `append_history`
    // command (or any history-writing command) for the renderer, and no
    // persistence command accepts or returns a filesystem path (the store
    // directory, e.g. app_data_dir, is native-only).
    assert!(
        !COMMANDS_SOURCE.contains("fn append_history"),
        "the renderer must not be able to append history"
    );
    assert!(
        !verifier::REGISTERED_COMMANDS.contains(&"append_history"),
        "append_history must never be a registered command"
    );
    assert!(
        !COMMANDS_SOURCE.contains("record_history"),
        "history recording is native app-core state, never an IPC command"
    );
    for forbidden in ["meta_dir", "meta_path", "app_data_dir", "store_path"] {
        assert!(
            !COMMANDS_SOURCE.contains(forbidden),
            "no IPC command may accept or expose a store path ({forbidden})"
        );
    }
    // The renderer-facing surface is read/clear only: the six persistence
    // commands are exactly these and none writes history.
    for command in [
        "get_all_preferences",
        "set_preference",
        "save_draft",
        "load_draft",
        "list_history",
        "clear_history",
    ] {
        assert!(
            COMMANDS_SOURCE.contains(&format!("pub fn {command}(")),
            "the persistence command {command} must exist in the command layer"
        );
    }
}

// ============================================================================
// Boundary 3: Database -> renderer. Text-only + redacted + bounded.
// ============================================================================

/// SYNTHETIC hostile payload (no real credential / PII). RFC-2606 host only.
const SYNTHETIC_SCRIPT: &str = "<script>SYNTHETIC-injection()</script>";
/// SYNTHETIC secret (not a real credential); redacted by the REAL redactor.
const SYNTHETIC_SECRET: &str = "s3cret-synthetic-token";

#[test]
fn inline_script_in_dbvalue_text_is_blocked_by_csp() {
    // A <script> tag in a synthetic DbValue::Text is inert text. CSP
    // script-src 'self' blocks inline execution: the real policy does not list
    // 'unsafe-inline', so the payload cannot run even if naively rendered.
    let cell = DbValue::Text(SYNTHETIC_SCRIPT.to_string());

    // (a) The cell is valid, bounded text (small) — it is delivered as TEXT,
    // never interpreted. validate_cell enforces the text ceiling; it passes
    // because the payload is short (text-only transport, not code).
    cell.validate_cell(&DEFAULT_LIMITS)
        .expect("short text cell is within bounds");

    // (b) The REAL CSP policy blocks inline script.
    let conf = parse(REAL_CONF);
    let real_csp = conf["app"]["security"]["csp"].as_str().expect("real csp");
    let directives = parse_csp(real_csp);
    let script_src = directives
        .get("script-src")
        .expect("script-src present in real CSP");
    assert!(
        !script_src_allows_inline(script_src),
        "real CSP must not allow inline script"
    );

    // (c) Discrimination: a policy that DID list 'unsafe-inline' would allow it.
    // This proves the check is the property that enforces safety (not a no-op).
    let permissive = vec!["'self'", "'unsafe-inline'"];
    assert!(
        script_src_allows_inline(&permissive),
        "a policy with 'unsafe-inline' must be detected as allowing inline"
    );

    // (d) The script tag is carried verbatim as inert text — exactly the
    // text-only-rendering invariant. It is never stripped or executed here.
    match &cell {
        DbValue::Text(s) => assert_eq!(s, SYNTHETIC_SCRIPT),
        _ => unreachable!("cell is Text"),
    }
}

#[test]
fn credential_bearing_uri_is_redacted_by_real_redactor() {
    // A credential-bearing URI smuggled in a DbValue::Text (database content /
    // an error string derived from it) must be neutralized by the REAL M0-04
    // redactor before the value could reach a renderable field. The synthetic
    // secret must NOT survive; the [REDACTED] token must appear.
    let raw = format!(
        "connect failed: postgres://user-synthetic:{pw}@host.invalid/db",
        pw = SYNTHETIC_SECRET
    );
    let cell = DbValue::Text(raw.clone());

    // Simulate the boundary redacting untrusted DB text before render.
    let renderable = match &cell {
        DbValue::Text(s) => redact(s),
        _ => unreachable!("cell is Text"),
    };
    assert!(
        !renderable.contains(SYNTHETIC_SECRET),
        "synthetic secret leaked through redactor: {renderable}"
    );
    assert!(
        renderable.contains(REDACTED_TOKEN),
        "missing redaction token"
    );
    assert!(
        !renderable.contains(&format!("user-synthetic:{SYNTHETIC_SECRET}")),
        "userinfo leaked: {renderable}"
    );

    // The raw cell still carries the secret (redaction is at the boundary, not
    // in the stored DbValue). This proves the boundary — not the type — is what
    // neutralizes it, and that the REAL redactor is the mechanism.
    assert!(raw.contains(SYNTHETIC_SECRET));

    // Also exercise the REAL ContractError path: a raw driver message carrying
    // the credential is stored only in its redacted form.
    let err = db900db_connectors::ContractError::new(
        ErrorCategory::AuthPermission,
        db900db_connectors::RetryClassification::Never,
        &raw,
        Some("28P01"),
        None,
        "auth_failed",
    );
    assert!(
        !err.redacted_message.as_str().contains(SYNTHETIC_SECRET),
        "secret leaked through ContractError redacted_message"
    );
}

// ============================================================================
// Boundary 2 (native -> renderer, bounded) + cross-generation typed protocol.
// ============================================================================

#[test]
fn oversized_envelope_is_rejected_by_real_validate() {
    // An oversized payload is rejected by the REAL M0-04 Envelope::validate +
    // DEFAULT_LIMITS BEFORE a renderer allocation could be driven by it.
    let over = DEFAULT_LIMITS.cell_string_max + 1;
    let oversized = Envelope {
        rows: vec![Row {
            values: vec![DbValue::Text("x".repeat(over))],
        }],
    };
    let err = oversized.validate(&DEFAULT_LIMITS).unwrap_err();
    assert_eq!(err.category, ErrorCategory::ResourceLimit);

    // Discrimination: a within-limit batch is accepted.
    let ok = Envelope {
        rows: vec![Row {
            values: vec![DbValue::Text("ok-synthetic".to_string())],
        }],
    };
    ok.validate(&DEFAULT_LIMITS)
        .expect("within-limit batch accepted");

    // And an over-ROW-count batch (independent axis) is also rejected.
    let too_many_rows = Envelope {
        rows: (0..DEFAULT_LIMITS.batch_row_absolute + 1)
            .map(|_| Row {
                values: vec![DbValue::Null],
            })
            .collect(),
    };
    let err = too_many_rows.validate(&DEFAULT_LIMITS).unwrap_err();
    assert_eq!(err.category, ErrorCategory::ResourceLimit);
}

#[test]
fn cross_generation_event_is_rejected_by_real_supervisor() {
    // A late event carrying the WRONG generation is dropped + counted by the
    // REAL M0-05 supervisor and never mutates operation state. This is the
    // stale-rejection rule from the operation protocol (threat model:
    // "fuzz cross-session input").
    let mut sup = Supervisor::with_cap_and_limits(4, DEFAULT_LIMITS);
    let session = sup.create_session_with_engine(EngineId::Sqlite);
    sup.begin_connect(session).expect("begin_connect");
    sup.connect_succeeded(session).expect("connect_succeeded");
    let current_gen = sup.session_generation(session).expect("connected gen");
    // Connect bumped the generation from ZERO; a stale event uses ZERO.
    assert_ne!(current_gen, Generation::ZERO);

    let (op, gen) = sup
        .start_operation(
            session,
            OperationLane::Interactive,
            db900db_core::OperationKind::Read,
        )
        .expect("start_operation");
    assert_eq!(gen, current_gen);

    // Stale event: correct session + operation but WRONG (old) generation.
    let stale = OperationEvent::advance(
        session,
        op,
        Generation::ZERO,
        Sequence::synthetic(1),
        OperationState::Completed,
    );
    let outcome = sup.apply_event(stale).expect("apply_event ok");
    assert_eq!(outcome, ApplyOutcome::Dropped(DropReason::StaleGeneration));
    // The drop was counted; state is unchanged (still Running, not Completed).
    assert_eq!(sup.violations().stale_generation, 1);
    assert_eq!(sup.operation_state(op), Some(OperationState::Running));

    // Discrimination: a current-generation, monotonic-sequence event is Applied.
    let good = OperationEvent::advance(
        session,
        op,
        gen,
        Sequence::synthetic(1),
        OperationState::Completed,
    );
    let outcome = sup.apply_event(good).expect("apply_event ok");
    assert_eq!(outcome, ApplyOutcome::Applied);
    assert_eq!(sup.operation_state(op), Some(OperationState::Completed));
}

// ============================================================================
// Discrimination anchor: accept real AND reject dangerous, side by side.
// ============================================================================

#[test]
fn verifier_accepts_real_and_rejects_dangerous() {
    // The single discriminating proof the reviewer brief asks for: the verifier
    // ACCEPTS the real config AND REJECTS a dangerous variant of it. A verifier
    // that accepted both (or rejected both) would fail here.
    let real = verify_boundary(&parse(REAL_CONF), &parse(REAL_CAP));
    let dangerous = verify_boundary(&parse(REAL_CONF), &parse(DANGEROUS_CAP));
    assert!(real.is_ok(), "real config must be accepted: {real:?}");
    assert!(dangerous.is_err(), "dangerous config must be rejected");
}
