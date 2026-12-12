# ADR-0001: Tauri, Svelte, and Rust desktop stack

Status: Proposed pending M0 feasibility evidence  
Date: 2026-08-11

## Context

900DB must connect natively to four database engines, keep credentials local, work without a hosted backend, ship across Windows/macOS/Linux, and remain usable on a two-core/4 GiB class machine. Existing 900 Labs desktop projects also use Tauri, Rust, and Svelte.

Electron provides a mature JavaScript driver ecosystem and consistent Chromium renderer but bundles Chromium/Node and carries a higher baseline distribution/resource cost. Wails, Flutter, Qt, and Neutralino are possible but introduce a separate ecosystem or more bespoke native security/IPC work.

## Decision

Use Tauri 2 with a static Svelte 5/TypeScript/Vite renderer and Rust workspace core. Use built-in engine-specific Rust adapters: `tokio-postgres`, `mysql_async`, `rusqlite` with bundled SQLite, and the official `mongodb` Rust driver, subject to dependency/license/security validation.

Use bounded JSON/tagged-value IPC, a native operation supervisor, no hosted backend, no local HTTP server, and no bundled Chromium runtime.

## Consequences

- Smaller app payload and lower intended baseline memory than an Electron design.
- Credentials/drivers remain behind a native capability boundary.
- System WebView variance, especially Linux WebKitGTK and Windows offline WebView2 installation, becomes a release-test responsibility.
- Rust adapter work is more deliberate than sharing Node database packages.
- Native type fidelity and engine differences remain explicit.

## Validation and rollback

Before acceptance, M0 must prove install/launch on the proposed OS matrix, the performance budget on qualification hardware, bounded query IPC, exact cancellation paths, secure credential flow, and zero unexpected egress. If the system WebView stack fails those gates, reopen the shell comparison before product implementation expands.

## Revisit trigger

- M0 misses baseline launch/RSS/package targets by more than the approved tolerance.
- Required system WebView versions cannot be supported safely on the target OS matrix.
- A driver cannot provide required TLS, cancellation, type fidelity, or license/security properties.

## References

- [Tauri architecture](https://v2.tauri.app/concept/architecture/)
- [Tauri process model](https://v2.tauri.app/concept/process-model/)
- [Tauri capabilities](https://v2.tauri.app/security/capabilities/)
