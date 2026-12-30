# Privacy model

900DB is designed as a local-first desktop application with no required 900DB or 900 Labs account.

## Default behavior in the experimental preview and development builds

- No telemetry, analytics, crash upload, remote logging, advertisements, or remote fonts.
- No automatic update check or driver download.
- No cloud workspace or hosted synchronization service.
- The application communicates only with a database endpoint the user configures or an external link/update action the user explicitly opens.
- SQLite, settings, drafts, query history policy, and offline help remain usable without internet access.

The experimental SQLite preview uses local files. [Continuous network and DNS verification](docs/reference/network-egress.md) from installation through shutdown remains open for this preview.

## Local data

Connection metadata, preferences, drafts, and bounded history will be stored in the operating-system application-data directory. Passwords, tokens, and private-key passphrases will not be stored in profile files; the native core will resolve an opaque reference through the OS credential store. If a secure store is unavailable, the safe fallback is to ask each session rather than remember plaintext.

The preview and development builds store a local query draft and a capped executed-statement history in the application-data directory, and the Settings / Activity surfaces can clear that history. Profile and credential-store controls arrive with saved profiles. The application will provide clear controls to remove profiles, remove associated credential-store entries, and preview any support bundle before export.

## Database data

Query text, schema names, result data, documents, and exports can be sensitive. They will not be included in normal logs or support bundles. Result data will remain in bounded memory windows and user-chosen export files; 900DB will not upload it.

Connecting to a remote database necessarily sends data to that database server according to the query the user executes. That is not a connection to 900 Labs.

## Future changes

Any updater, optional crash reporting, plugin, AI integration, or collaboration feature requires a new threat/privacy review, explicit data-flow documentation, and opt-in controls. Core database management must continue to work without it.

See [docs/reference/network-egress.md](docs/reference/network-egress.md) for the planned egress ledger.

