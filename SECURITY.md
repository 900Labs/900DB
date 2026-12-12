# Security policy

900DB is not released. This policy applies to the specification and to the unreleased development build in this repository, and will be expanded before the first binary release.

## Report privately

Do not open a public issue for a vulnerability, exposed credential, private database endpoint, or sensitive diagnostic. Email `security@900labs.com` with the subject `900DB security report`.

Include only the minimum safe information needed to reproduce the issue. Do not send production data or working credentials. If encrypted reporting or GitHub Private Vulnerability Reporting becomes available, this file will list the verified route and key fingerprint.

## In scope

- Specification defects that would create credential disclosure, unintended database writes, TLS downgrade, renderer/native privilege escalation, unsafe exports, or misleading security guarantees if implemented.
- Future application, installer, update, credential-store, IPC, database-adapter, import/export, and release-chain vulnerabilities.
- Dependency or build provenance issues that affect distributed 900DB artifacts.

## Out of scope

- Vulnerabilities in a database server not caused by 900DB.
- Social engineering, denial-of-service against public community systems, or automated testing that harms third parties.
- Reports requiring access to data or systems you do not own or have permission to test.
- Claims that merely restate an unsupported operating system or engine version.

## Security principles

- No required account, hosted control plane, telemetry, or hidden background egress.
- Secrets resolved only in the native core and OS credential store.
- Verified TLS defaults with no silent downgrade.
- Strict, versioned IPC capabilities; no shell or arbitrary filesystem access from the renderer. The open-database and export destinations are chosen in native OS dialogs inside the native commands; the renderer does not transmit filesystem paths.
- Database content treated as hostile input.
- Read-only-by-default sessions and explicit destructive-operation gates.
- Streaming, bounded results and exports.
- Signed packages, checksums, SBOM, and provenance before stable release.

See the public [security architecture](docs/development/security.md) and [privacy model](PRIVACY.md).

## Coordinated disclosure

900 Labs will acknowledge reports when the reporting channel is operational, investigate impact, keep reporters informed when practical, and coordinate a fix and disclosure. Timelines depend on severity and release readiness; this is not a bounty program or guaranteed response SLA.

