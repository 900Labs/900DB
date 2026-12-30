# Governance

900DB uses maintainer-led governance under 900 Labs.

Maintainers set release scope, review contributions, manage repository access, and make final decisions when consensus is not reached. Decisions should favor data integrity, explicit user control, offline operation, privacy, accessibility, modest hardware requirements, engine-native correctness, and a codebase that volunteers can understand.

## Decision classes

The following require a public issue or architecture decision record and maintainer approval:

- Changes to product invariants or supported platforms/engines.
- Credential, TLS, IPC, filesystem, network, updater, plugin, or release design.
- Persistence formats and migrations.
- Destructive-operation or read-only behavior.
- New background network traffic or telemetry.
- Dependencies that materially change licensing, bundle size, memory, or attack surface.

Small, reversible fixes can go directly to a pull request. Release-critical changes should receive review from someone other than the author when practical.

## Maintainers

Maintainers are invited based on sustained, constructive contributions and sound judgment. Access may be reduced after prolonged inactivity, security concerns, conflicts of interest, or conduct violations. See [Maintainers](MAINTAINERS.md) for current stewardship and role assignments.

## Conflicts and appeals

Maintainers disclose material conflicts and recuse themselves where appropriate. A contributor may request a second maintainer review of a consequential decision. 900 Labs retains final stewardship responsibility for releases, security response, and use of the 900DB name.

## Policy changes

Governance and policy changes are made through pull requests so the reasoning and result remain visible.

