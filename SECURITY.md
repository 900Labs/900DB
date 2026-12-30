# Security policy

This policy covers the source, experimental SQLite builds and their distribution. The optional Apple Silicon disk image is **unsigned and unnotarized**. Leave macOS protections enabled. [Verify the checksum](docs/getting-started/install-and-verify.md) before use. A matching checksum cannot authenticate the publisher.

## Report privately

[Report a vulnerability privately on GitHub](https://github.com/900Labs/900DB/security/advisories/new). Do not open a public issue for a vulnerability, exposed credential, private database endpoint or sensitive diagnostic.

Include the version or commit and the minimum safe steps needed to reproduce the issue. Use synthetic data. Never send production data, working credentials or unredacted logs.

## In scope

- Specification defects that would create credential disclosure, unintended database writes, TLS downgrade, renderer/native privilege escalation, unsafe exports, or misleading security guarantees if implemented.
- Application, installer, update, credential-store, IPC, database-adapter, import/export, and release-chain vulnerabilities.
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

900 Labs triages security reports for the experimental preview, investigates impact and coordinates fixes and disclosure. Response times vary. There is no guaranteed response time or bounty program.

