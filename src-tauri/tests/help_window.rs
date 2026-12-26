//! SPRINT-020 (M1 packet 13, first slice) installed-help window unit proof.
//!
//! Exercises the REAL command-surface source (`commands.rs`, pulled in
//! directly via `#[path]` — the desktop crate is a `[[bin]]`, so `commands`
//! is not otherwise importable from `tests/`; same pattern as
//! `tests/app_connect.rs`). Proves the pure boundary properties of the
//! installed-help window:
//!
//! 1. **Navigation predicate** (`help_allows_url`): ONLY the app-local
//!    origins pass (`tauri://localhost`, `https://tauri.localhost`,
//!    `http://tauri.localhost`, and the dev origin `http://localhost:1420`
//!    in debug builds only — SPRINT-024 M2), within the help package.
//!    Simple section fragments on bundled links are allowed. External https/http/ws, `data:`/`blob:`,
//!    scheme-relative, lookalike host/port, userinfo, odd-casing, and
//!    non-help app paths are all blocked. The profile-pure variant
//!    (`help_allows_url_profile(url, false)`) pins the RELEASE behavior:
//!    the dev origin is rejected there.
//! 2. **Constants**: the window label, entry URL, and allowed-origin
//!    inventory are pinned so the window identity cannot drift silently.
//! 3. **Error redaction shape**: any underlying open-or-focus failure maps to
//!    the SAME static message — no path, OS, or driver detail can cross the
//!    boundary.
//! 4. **Deep-link validator** (`help_page_url`, SPRINT-021): only relative
//!    `help/<page>.html` paths pass; traversal, absolute, non-html, encoded,
//!    backslash, case-trick, suffix-abuse, and empty inputs all fail closed.
//!
//! No runtime, no webview, no network. The open-or-focus creation path itself
//! is deliberately thin (see `commands.rs`) and is NOT mock-exercised here:
//! the optional `tauri` dev-dependency `test` feature (mock runtime) does not
//! support creating webview windows, so exercising it would require forcing
//! the mock beyond its supported surface. The limitation is disclosed instead
//! of forced (sprint contract, item 6).
//!
//! All hosts/tokens are synthetic (RFC-2606 `.invalid` / synthetic names).

#[allow(dead_code)]
#[path = "../src/app.rs"]
mod app;

#[allow(dead_code)]
#[path = "../src/commands.rs"]
mod commands;

use commands::{
    help_allows_url, help_allows_url_profile, help_navigate_url, help_page_url, origin_prefix,
    redacted_help_error, HELP_ALLOWED_ORIGINS, HELP_DEV_ORIGIN, HELP_ENTRY_URL, HELP_OPEN_ERROR,
    HELP_WINDOW_LABEL,
};

// ============================================================================
// 1. Navigation predicate: allow ONLY app-local origins.
// ============================================================================

#[test]
fn predicate_allows_all_four_app_local_origin_forms() {
    // The positive anchor: every packaged form plus the dev origin, in bare
    // and path-qualified forms, passes.
    for url in [
        "tauri://localhost/help/index.html",
        "https://tauri.localhost/help/index.html",
        "http://tauri.localhost/help/index.html",
        "http://localhost:1420/help/index.html",
    ] {
        assert!(help_allows_url(url), "app-local URL must be allowed: {url}");
    }
}

#[test]
fn bundled_section_links_work_only_on_eligible_help_origins() {
    for origin in HELP_ALLOWED_ORIGINS {
        for page in [
            "/help/user-guide/browse-data/#filter-rows",
            "/help/reference/capability-matrix/#sqlite-operation-controls",
            "/help/reference/capability-matrix/index.html#sqlite-operation-controls",
            "/help/reference/capability-matrix/#sqlite-workspace",
            "/help/reference/capability-matrix/index.html#sqlite-workspace",
            "/help/reference/capability-matrix/#sqlite-schema-discovery",
            "/help/reference/capability-matrix/index.html#sqlite-schema-discovery",
            "/help/reference/capability-matrix/#sqlite-result-limits",
            "/help/reference/capability-matrix/index.html#sqlite-result-limits",
            "/help/reference/capability-matrix/#sqlite-export",
            "/help/reference/capability-matrix/index.html#sqlite-export",
            "/help/user-guide/exports/#formats",
            "/help/user-guide/exports/index.html#formats",
            "/help/reference/troubleshooting/index.html#missing-draft-or-activity-history",
            "/help/index.html#section_2",
        ] {
            let url = format!("{origin}{page}");
            assert!(help_allows_url_profile(&url, true), "{url}");
            assert_eq!(
                help_allows_url_profile(&url, false),
                *origin != HELP_DEV_ORIGIN
            );
        }
    }
    // A renderer command still supplies a page path only.
    let page = "help/user-guide/browse-data/index.html#filter-rows";
    assert!(help_page_url(page).is_none());
    assert!(help_navigate_url("tauri://localhost", page).is_none());
}

#[test]
fn section_links_do_not_admit_other_paths_or_url_syntax() {
    for url in [
        "https://example.invalid/help/#filter-rows",
        "tauri://localhost/#filter-rows",
        "tauri://localhost/helpish/#filter-rows",
        "tauri://localhost/help/../#filter-rows",
        "tauri://localhost/help/%2e%2e/#filter-rows",
        "tauri://localhost/help/?q=1#filter-rows",
        "tauri://localhost/help/#",
        "tauri://localhost/help/#two#parts",
        "tauri://localhost/help/#section?q=1",
        "tauri://localhost/help/#two words",
        "tauri://localhost/help/#%2e%2e",
        "tauri://localhost/help/#../index",
        "tauri://localhost/help/#a\\b",
        "tauri://localhost/help/#https://example.invalid",
    ] {
        assert!(!help_allows_url_profile(url, true), "{url}");
    }
}

#[test]
fn predicate_blocks_external_https_http_and_ws() {
    // SYNTHETIC external hosts (RFC-2606 `.invalid` / example.com only).
    for url in [
        "https://example.invalid/",
        "https://example.invalid/docs/page.html",
        "http://example.com/",
        "http://example.com/help/index.html",
        "ws://localhost:1420/socket",
        "wss://example.invalid/socket",
        "ftp://localhost/file",
        "file:///etc/hostname",
    ] {
        assert!(!help_allows_url(url), "external URL must be blocked: {url}");
    }
}

#[test]
fn predicate_blocks_data_and_blob_urls() {
    for url in [
        "data:text/html,SYNTHETIC-payload",
        "data:text/html;base64,SYNTHETIC=",
        "blob:https://example.invalid/synthetic-uuid",
    ] {
        assert!(
            !help_allows_url(url),
            "inline/pseudo URL must be blocked: {url}"
        );
    }
}

#[test]
fn predicate_blocks_scheme_relative_and_empty_urls() {
    // Scheme-relative forms must not ride the "no scheme" gap; empty/garbage
    // input fails closed.
    for url in [
        "//example.com/x",
        "//tauri.localhost/x",
        "",
        "   ",
        "not a url",
    ] {
        assert!(!help_allows_url(url), "must be blocked: {url:?}");
    }
}

#[test]
fn predicate_blocks_lookalike_hosts_ports_and_userinfo() {
    // Prefix-match bypass attempts: a lookalike host, a longer port, a
    // port-suffixed host, and a userinfo form must ALL fail even though they
    // begin with an allowed-origin prefix (or contain it).
    for url in [
        "https://tauri.localhost.evil.example/",
        "http://localhost:14200/",
        "http://localhost:1420.evil.example/",
        "http://localhost:1420evil.example/",
        "http://synthetic-user@localhost:1420/",
        "http://localhost:1420@evil.example/",
    ] {
        assert!(!help_allows_url(url), "lookalike must be blocked: {url}");
    }
}

#[test]
fn predicate_blocks_external_urls_with_odd_casing() {
    // URL schemes/hosts are case-insensitive, so the predicate normalizes —
    // but normalization must only ever HELP allow app-local forms, never
    // admit an external one written in odd casing.
    for url in [
        "HTTPS://EXAMPLE.INVALID/",
        "HTTP://Example.Com/",
        "Ws://LOCALHOST:1420/socket",
        "DATA:text/html,SYNTHETIC",
        "tAuRi://evil.example/",
        "HTTPS://TAURI.LOCALHOST.EVIL.EXAMPLE/",
    ] {
        assert!(
            !help_allows_url(url),
            "odd-cased external URL must be blocked: {url}"
        );
    }
}

#[test]
fn predicate_allows_app_local_origins_with_odd_casing() {
    // The mirror direction: an app-local origin written in odd casing (a
    // case-changed webview URL) still resolves, because the comparison is
    // normalized, not literal.
    for url in [
        "TAURI://LOCALHOST/help/index.html",
        "HtTpS://TaUrI.lOcAlHoSt/help/index.html",
        "HTTP://TAURI.LOCALHOST/help/index.html",
        "Http://LocalHost:1420/help/index.html",
    ] {
        assert!(
            help_allows_url(url),
            "odd-cased app-local URL must be allowed: {url}"
        );
    }
}

#[test]
fn predicate_requires_a_boundary_after_the_origin() {
    // Discrimination: an exact-prefix match that is NOT followed by end or
    // `/` must fail even for a trusted-looking prefix.
    assert!(!help_allows_url("http://localhost:1420"));
    assert!(!help_allows_url("http://localhost:1420/"));
    assert!(help_allows_url("http://localhost:1420/help/index.html"));
    assert!(!help_allows_url("http://localhost:1420?x=1"));
    assert!(!help_allows_url("http://localhost:1420#frag"));
    assert!(!help_allows_url("http://localhost:1420\\evil"));
}

#[test]
fn predicate_confines_navigable_paths_to_help_pages() {
    // SPRINT-024 M2 defense in depth: an allowed ORIGIN with a non-help path
    // is blocked, including the app root.
    for url in [
        "http://localhost:1420/other.html",
        "http://localhost:1420/app/main.js",
        "https://tauri.localhost/some-other-route",
        "http://tauri.localhost/index.html",
        "tauri://localhost/help/../escape.html",
        "tauri://localhost/help/%2e%2e/escape.html",
        "tauri://localhost/",
    ] {
        assert!(
            !help_allows_url(url),
            "non-help path must be blocked: {url}"
        );
    }
    // The packaged deep-link shapes keep working: help index and nested
    // help pages (including query-less relative assets under /help/).
    // The app root is no longer navigable from the help window.
    for url in [
        "tauri://localhost/help/index.html",
        "https://tauri.localhost/help/user-guide/menus-and-commands/index.html",
        "http://tauri.localhost/help/search/search_index.json",
    ] {
        assert!(help_allows_url(url), "help path must be allowed: {url}");
    }
}

#[test]
fn release_profile_rejects_the_dev_origin() {
    // SPRINT-024 M2 negative fixture: the profile-pure predicate with the
    // dev origin DISABLED (the release-profile behavior) rejects every dev
    // URL while keeping every packaged origin + help path.
    for url in [
        "http://localhost:1420",
        "http://localhost:1420/",
        "http://localhost:1420/help/index.html",
        "Http://LocalHost:1420/help/index.html",
    ] {
        assert!(
            !help_allows_url_profile(url, false),
            "the release profile must reject the dev origin: {url}"
        );
    }
    for url in [
        "tauri://localhost/help/index.html",
        "https://tauri.localhost/help/x.html",
        "http://tauri.localhost/help/x.html",
    ] {
        assert!(
            help_allows_url_profile(url, false),
            "packaged origins must stay navigable in release: {url}"
        );
    }
    // Discrimination, both directions: the debug profile (allow_dev_origin =
    // true) still admits the dev origin, and the release profile still
    // blocks external hosts.
    assert!(help_allows_url_profile(
        "http://localhost:1420/help/index.html",
        true
    ));
    assert!(!help_allows_url_profile("https://example.invalid/", false));
    assert!(!help_allows_url_profile("https://example.invalid/", true));
}

// ============================================================================
// 2. Constants: pin the window identity and allowed-origin inventory.
// ============================================================================

#[test]
fn help_window_constants_are_pinned() {
    assert_eq!(HELP_WINDOW_LABEL, "help");
    assert_eq!(HELP_ENTRY_URL, "help/index.html");
    // The dev origin is exactly the strict-localhost devUrl form pinned by
    // the boundary verifier, and it is a MEMBER of the origin inventory
    // (honored only in debug builds — see the profile tests above).
    assert_eq!(HELP_DEV_ORIGIN, "http://localhost:1420");
    assert!(HELP_ALLOWED_ORIGINS.contains(&HELP_DEV_ORIGIN));
}

#[test]
fn allowed_origin_inventory_is_exactly_the_app_local_forms() {
    // Any change to the origin allowlist (adding or removing an origin) must
    // be a deliberate edit visible in this snapshot.
    assert_eq!(
        HELP_ALLOWED_ORIGINS,
        &[
            "tauri://localhost",
            "https://tauri.localhost",
            "http://tauri.localhost",
            "http://localhost:1420",
        ]
    );
    // Bare origins (no /help/ path) must NOT navigate — that would load the
    // main app shell in the help window.
    for origin in HELP_ALLOWED_ORIGINS {
        assert!(
            !help_allows_url(origin),
            "bare origin must not navigate: {origin}"
        );
        let help = format!("{origin}/help/index.html");
        if *origin == HELP_DEV_ORIGIN {
            assert!(
                help_allows_url(&help),
                "dev-origin help path must be allowed in debug: {help}"
            );
        } else {
            assert!(
                help_allows_url(&help),
                "packaged help path must be allowed: {help}"
            );
        }
    }
    // The dev origin matches the strict-localhost devUrl pinned by the
    // boundary verifier (no remote dev origin could sneak in here).
    assert!(HELP_ALLOWED_ORIGINS.contains(&"http://localhost:1420"));
}

// ============================================================================
// 3. Error redaction shape: static message, no dynamic detail.
// ============================================================================

/// A SYNTHETIC underlying error whose `Display` deliberately carries the
/// shapes that must NEVER reach the renderer: an OS error string, a path, and
/// an errno. Not a real error, not a real path.
#[derive(Debug)]
struct SyntheticUnderlyingError;

impl std::fmt::Display for SyntheticUnderlyingError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "os error 2: No such file or directory (path: /synthetic/path/help/index.html)"
        )
    }
}

impl std::error::Error for SyntheticUnderlyingError {}

#[test]
fn help_open_error_is_a_static_redacted_message() {
    let mapped = redacted_help_error(&SyntheticUnderlyingError);
    // The mapped error is EXACTLY the static constant — not derived from the
    // source error in any way.
    assert_eq!(mapped, HELP_OPEN_ERROR);
    assert_eq!(mapped, "Local help could not be opened.");
    // Shape pin: the static message carries no path separator, no colon, no
    // OS/driver vocabulary, so a future edit that reintroduces dynamic detail
    // fails here.
    assert!(!mapped.contains('/'));
    assert!(!mapped.contains(':'));
    assert!(!mapped.contains("os error"));
    assert!(!mapped.contains("/synthetic/path"));
    // Discrimination: the source error DOES carry all of those, proving the
    // mapper (not the input) is what neutralizes them.
    let raw = SyntheticUnderlyingError.to_string();
    assert!(raw.contains('/') && raw.contains("os error"));
}

// ============================================================================
// 4. Deep-link validator (SPRINT-021): help_open's optional `page` argument.
// ============================================================================

#[test]
fn page_validator_accepts_only_wellformed_relative_help_pages() {
    // Positive anchor: nested relative .html pages under help/ (the shapes
    // the bundled offline package actually uses) pass and round-trip
    // verbatim. Dot segments that cannot escape (single '.') stay accepted,
    // matching the ^help/[A-Za-z0-9_/.-]+\.html$ contract.
    for page in [
        "help/index.html",
        "help/user-guide/menus-and-commands/index.html",
        "help/databases/postgresql/index.html",
        "help/a/b-c_d.e/index.html",
        "help/./index.html",
    ] {
        assert_eq!(
            help_page_url(page),
            Some(page.to_string()),
            "valid page must round-trip: {page}"
        );
    }
}

#[test]
fn page_validator_rejects_traversal_absolute_and_missing_extension() {
    // Each SYNTHETIC attack isolates one axis: parent traversal, absolute
    // path, non-.html target, embedded traversal, non-help prefix, and
    // bare-prefix shapes.
    for page in [
        "help/../secret.html",
        "/etc/x.html",
        "help/databases/overview",
        "help/a/../../secret.html",
        "help/a..b.html",
        "scripts/x.js",
        "help/",
        "help/.html",
        "",
    ] {
        assert_eq!(
            help_page_url(page),
            None,
            "malformed page must be rejected: {page:?}"
        );
    }
}

#[test]
fn page_validator_rejects_dotsuffix_and_empty_stem_shapes() {
    // ".html" suffix abuse: any ".." substring — including one spanning the
    // stem/suffix boundary — fails, as does a path ending below the suffix.
    for page in ["help/x.html/..", "help/..html", "help/...html"] {
        assert_eq!(help_page_url(page), None, "must be rejected: {page:?}");
    }
}

#[test]
fn page_validator_rejects_encoded_backslash_query_and_fragment_tricks() {
    // Percent-encoded traversal, backslash separators, query/fragment
    // separators, whitespace, and non-help casing all fail closed on the
    // character allowlist alone.
    for page in [
        "help/%2e%2e/secret.html",
        "help/..%2fsecret.html",
        "help/..\\secret.html",
        "help/index.html?x=1",
        "help/index.html#section",
        "help/my page.html",
        "HELP/index.html",
        "Help/../secret.html",
    ] {
        assert_eq!(help_page_url(page), None, "must be rejected: {page:?}");
    }
}

#[test]
fn page_validator_accepts_overlong_but_wellformed_pages() {
    // Length is not a security axis here: an overlong but structurally valid
    // page stays inside help/ and is accepted (bounded by the allowlist, it
    // cannot escape the package).
    let long = format!("help/{}.html", "a".repeat(1024));
    assert_eq!(help_page_url(&long), Some(long.clone()));
    // The mirror: overlong input with traversal still fails.
    let bad = format!("help/{a}/../{a}.html", a = "a".repeat(512));
    assert_eq!(help_page_url(&bad), None);
}

// ============================================================================
// 5. Navigation-URL assembly for an ALREADY-OPEN help window (remediation
//    F-1): a validated page must reach the existing window, focus-only was a
//    silent drop of the requested topic.
// ============================================================================

#[test]
fn navigate_url_combines_every_allowed_origin_with_a_validated_page() {
    for origin in HELP_ALLOWED_ORIGINS {
        let combined = help_navigate_url(origin, "help/user-guide/index.html");
        assert_eq!(
            combined,
            Some(format!("{origin}/help/user-guide/index.html")),
            "allowed origin must combine: {origin}"
        );
        // The returned URL is predicate-accepted by construction.
        assert!(help_allows_url(combined.as_deref().unwrap()));
    }
}

#[test]
fn navigate_url_rejects_origins_the_predicate_blocks() {
    // SYNTHETIC external hosts only. "null" is the opaque-origin
    // serialization shape a naive `Url::origin()` helper would produce for
    // the non-special `tauri://` scheme — it must fail closed here.
    for origin in [
        "https://example.invalid",
        "http://tauri.localhost.evil.example",
        "http://localhost:14200",
        "null",
        "",
        "   ",
        "//tauri.localhost",
    ] {
        assert_eq!(
            help_navigate_url(origin, "help/index.html"),
            None,
            "blocked origin must yield None: {origin}"
        );
    }
}

#[test]
fn navigate_url_reuses_the_page_validator_matrix() {
    // Valid samples from the §4 matrix combine; invalid samples stay
    // rejected even with an allowed origin (the helper re-validates the page
    // independently of its caller).
    for page in [
        "help/index.html",
        "help/user-guide/menus-and-commands/index.html",
        "help/databases/postgresql/index.html",
    ] {
        assert_eq!(
            help_navigate_url("http://localhost:1420", page),
            Some(format!("http://localhost:1420/{page}"))
        );
    }
    for page in [
        "help/../secret.html",
        "/etc/x.html",
        "scripts/x.js",
        "help/databases/overview",
        "",
    ] {
        assert_eq!(
            help_navigate_url("http://localhost:1420", page),
            None,
            "invalid page must yield None: {page:?}"
        );
    }
}

#[test]
fn navigate_url_normalizes_trailing_slashes_and_whitespace() {
    assert_eq!(
        help_navigate_url("http://localhost:1420/", "help/index.html"),
        Some("http://localhost:1420/help/index.html".to_string())
    );
    assert_eq!(
        help_navigate_url("  tauri://localhost  ", "help/index.html"),
        Some("tauri://localhost/help/index.html".to_string())
    );
}

#[test]
fn origin_prefix_extracts_authority_without_path_for_all_origin_forms() {
    // The positional extraction covers every packaged origin form —
    // including the non-special `tauri://` scheme that `Url::origin()`
    // serializes as an opaque "null".
    assert_eq!(
        origin_prefix("http://localhost:1420/help/index.html"),
        "http://localhost:1420"
    );
    assert_eq!(
        origin_prefix("https://tauri.localhost/help/index.html"),
        "https://tauri.localhost"
    );
    assert_eq!(
        origin_prefix("tauri://localhost/help/x.html"),
        "tauri://localhost"
    );
    assert_eq!(
        origin_prefix("http://tauri.localhost/"),
        "http://tauri.localhost"
    );
    assert_eq!(
        origin_prefix("http://tauri.localhost"),
        "http://tauri.localhost"
    );
}
