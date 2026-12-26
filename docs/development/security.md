# Security architecture

900DB is a privileged local database client. The renderer, database content, imports, query text, and remote endpoint are separate trust domains.

## Assets

- Credentials and client key material.
- Database content, schema, query history, exports, and local workspace state.
- The user's filesystem and OS account reachable through native capabilities.
- Release/update signing and provenance.
- Trust in TLS, read-only indicators, and destructive confirmations.

## MVP controls

- Secrets stay in OS credential storage and native memory; renderer commands use profile IDs.
- Remote connections default to certificate and hostname verification with no silent downgrade.
- Strict packaged Content Security Policy, no remote page in the privileged WebView, and no arbitrary shell/filesystem/socket capabilities.
- Native Open/Save dialogs and purpose-scoped paths/handles.
- Database values/metadata render as text; no HTML, Markdown execution, remote image, or dangerous URL handling.
- Generated operations bind scalar values and quote allow-listed identifiers through the adapter.
- Raw query consoles require explicit Run and never auto-execute imports or recovered drafts.
- The [shutdown decision](architecture.md#native-window-shutdown) carries only a native request number and a yes or no reply. The main window cannot initiate process exit through that reply, choose an exit code or target another window. Draft text uses the existing bounded save command.
- New sessions start safe/read-only; write elevation is named, time/session limited, and still subordinate to server permissions.
- Destructive/unknown operations fail closed into stronger preview and confirmation.
- [CSV export](../user-guide/exports.md#formats) prefixes formula-like text with an apostrophe, including when whitespace or byte order marks precede the trigger.
- Minimal capped logs with typed redaction and user-previewed support bundles.
- No plugins, auto-update, dynamic driver download, or native extension loading in MVP.

## Known limits

900DB cannot protect against a compromised unlocked OS/root account, an overprivileged database role, or a hostile database administrator controlling the server. Client read-only classification is defense in depth, not a database authorization boundary. An export is not a backup.

## Review triggers

Revisit the threat model for any updater, plugin, SSH tunnel, additional engine/auth mechanism, database import/write UI, AI integration, collaboration feature, sandbox change, or new network destination.

See `SECURITY.md` in the repository root (outside this offline documentation tree), [data handling](../reference/data-handling.md), and [network egress](../reference/network-egress.md).

