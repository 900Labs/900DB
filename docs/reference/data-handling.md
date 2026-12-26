# Data handling

This page describes the intended storage and retention boundary.

| Data class | Planned location | Default retention | Never included in |
|---|---|---|---|
| Password/token/passphrase | OS credential store | Until profile/credential removal | Renderer state, logs, profile export, support bundle |
| Connection metadata | OS app-data directory | Until profile removal | Public diagnostics without explicit redaction |
| Query drafts | Local workspace | One draft shared across database files. A successful blank replaces it with empty text. Clearing Activity leaves it intact. | Telemetry or automatic upload |
| Query history | Local app data directory | The SQLite workspace keeps up to 100 Activity entries. The exact SQL can be saved even if an accepted Query preview fails or is cancelled. Backup and recovery copies can retain earlier SQL after you clear Activity. | Support bundle |
| Result window | Bounded memory | Session/eviction | Logs, crash upload, automatic persistence |
| Export | User-selected filesystem path | User-controlled | Any 900 Labs service |
| Local diagnostics | Owner-readable, capped/rotating | Proposed 7 days or 10 MiB | Query text, values, results, hosts, usernames, file paths |
| Offline help | Installed app resources | Versioned with release | Third-party trackers/assets |

SQLite workspace recovery can leave a local copy of the metadata database and its companion files in the app data directory. These copies can include drafts and exact SQL, including passwords or tokens typed into a statement. Clearing Activity changes the current database only. Treat [recovery files](troubleshooting.md#missing-draft-or-activity-history) as private.

“Clear local data” will preview separate actions for workspace state, logs, profiles, and credential-store entries. Removing a profile must not falsely imply a secret was removed unless the credential-store deletion succeeds.

Database values, object names, comments, errors, imported files, and saved queries are untrusted. They are rendered as text, size/depth bounded, and never treated as HTML or executable code.

