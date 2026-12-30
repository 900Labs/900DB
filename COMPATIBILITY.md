# Compatibility policy

Compatibility claims will be based on release-tested fixtures, not on what a driver happens to accept.

## Capability states

- **Supported:** exercised in the release matrix and covered by documented acceptance fixtures.
- **Best effort:** may work but is not part of the release gate.
- **Unsupported:** disabled or explicitly outside scope.

Each engine capability is separately classified: connect, discover, describe, browse, query, cancel, transaction, export, data edit, and schema write.

## Proposed MVP engine matrix

The exact matrix is an M0 decision and may change before a packaged release:

| Engine | Proposed release-tested baseline | Notes |
|---|---|---|
| PostgreSQL | 15, 16, 17, 18 | Keep versions only while upstream-supported and fixture-green. |
| MySQL | 8.4 LTS | Test current innovation releases as canaries, not automatic support. |
| SQLite | Bundled SQLite and a legacy file created with 3.35.5 | The development build uses SQLite 3.55.0. The [file compatibility test](src-tauri/tests/app_sqlite_compatibility.rs) covers Browse, Query and a reviewed update on a copy. |
| MongoDB | 8.0 plus current stable canary | Mongo field structure is sampled/inferred, never authoritative. |
| MariaDB | Best effort until separately fixture-tested | Do not claim MySQL parity merely because the wire protocol is related. |

## Experimental previews

The first SQLite alpha targets Apple Silicon on macOS. Preview notes describe the specific build and environment exercised. Performance and installation on older hardware, Intel Macs, Windows and Linux remain unverified for this target.

## Proposed desktop tiers

The first feasibility milestone must validate these on **named physical** low-spec hardware before the README calls them supported. Assumed/simulated classes in [system requirements](docs/getting-started/system-requirements.md) are planning placeholders only.

- Baseline hardware: x64 dual-core CPU, 4 GiB RAM (Windows/Linux), 2 GiB free disk, 1024×768 display.
- Windows targets: Windows 11 x64, with Windows 10 x64 only as a separately qualified ESU/LTSC compatibility tier.
- macOS: currently security-maintained releases on Intel and Apple Silicon (not macOS 12/13).
- Linux: named x64 distributions only after WebKitGTK package/install smoke tests (Ubuntu 24.04 LTS is the assumed first named distro).
- Not planned: 32-bit systems, Windows 7/8, or unsupported WebView/WebKit runtimes.

Older hardware and end-of-life operating systems are separate concerns. 900DB will optimize for modest machines without claiming security support for an OS its vendor no longer maintains.

See [docs/reference/capability-matrix.md](docs/reference/capability-matrix.md) and [docs/development/performance-budget.md](docs/development/performance-budget.md).
