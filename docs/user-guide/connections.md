# Connections

> **Pre-release.** Development builds open one SQLite file. Saved profiles and a connection wizard are planned.

## Open SQLite Database (today)

1. Choose **Open SQLite Database** on the start screen, or File → **Open SQLite database…** (`Mod+O`).
2. Pick the file in the operating-system dialog. The path stays in the native core. Cancelling the dialog creates no session and is not an error.
3. The session starts read-only. The start screen states that: "Open a SQLite file (Mod+O). New sessions start read-only." The button label stays **Open SQLite Database**.

**Disconnect** (Database menu) and **Close session** (File menu) close the native session. Elevation dies with it. Opening another file always starts read-only again.

Opening a database while connected starts a fresh session, even if you pick the same file. The editor keeps your draft. Previous results, errors, and pending write reviews clear, and the app closes the old session. Canceling the picker or choosing a file that cannot be opened keeps the current session available.

See [Schema inspection and safety](schema-safety.md) for the status-bar mode toggle.

## Planned: connection profiles

A connection profile will hold structured, non-secret metadata: engine, endpoint, default namespace, TLS settings, timeout, read-only intent, and an opaque credential reference. 900DB will parse pasted connection URIs but display and persist a redacted form.

### Credential choices (planned)

- **Ask each time:** always available and the fallback when no secure store is usable.
- **Save in system credential store:** password/token is resolved by the native core and not passed to the UI.
- **Do not save secret:** retain only non-secret profile data.

The OS credential-store crate exists in this repository and is not wired into the app.

### Remote security defaults (planned)

- PostgreSQL: hostname and certificate verification equivalent to `verify-full`.
- MySQL: certificate and hostname verification equivalent to `VERIFY_IDENTITY`.
- MongoDB: verified TLS; SRV connections use TLS by default.
- SQLite: show file path and read-only/read-write open mode; TLS does not apply.

900DB will not silently downgrade TLS or retry plaintext. A private CA must be attached explicitly to the profile. “Encrypted” and “verified” are distinct statuses.

## Safe mode

New sessions start in safe/read-only mode. This is a client safety control, not a permission boundary. Use a database identity that is server-enforced read-only for sensitive environments.

SSH tunneling, cloud-provider identity flows, and team-shared profiles are post-MVP work.
