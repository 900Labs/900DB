# Version and driver matrix

> **No adapter in this repository** except the SQLite development build. This table is a planning baseline, not a support claim. Pin exact driver versions, server image digests, and fixture results before the first release.

| Engine | Proposed Rust adapter | Proposed release-tested servers | Canary / best effort |
|---|---|---|---|
| PostgreSQL | `tokio-postgres` | 15, 16, 17, 18 | Newly released supported major in nightly CI. |
| MySQL | `mysql_async` | 8.4 LTS | Current innovation release in nightly CI. |
| SQLite | `rusqlite` 0.44.0 with `libsqlite3-sys` 0.41.0 | Bundled SQLite 3.55.0 and a file created by 3.35.5 | The development tests check the runtime version and SQLite source ID. |
| MongoDB | Official `mongodb` Rust driver | 8.0 | Current stable in nightly CI. |
| MariaDB | Same protocol family, separate capability path | None until approved | Explicit best effort only. |

Support expires when an upstream engine version leaves the approved policy or its pinned fixture no longer passes. Quarterly version refreshes are explicit changes with release notes.

The release matrix covers more than connection: TLS, discovery, type fidelity, paging, query errors, cancellation, transaction behavior, export, read-only enforcement, and destructive-operation classification.

