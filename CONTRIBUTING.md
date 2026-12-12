# Contributing to 900DB

Thank you for helping build a database tool that remains useful without subscriptions, reliable internet, or high-end hardware.

## Current phase

The repository is a pre-release Tauri 2 + Svelte 5 + Rust workspace. Library crates for the connector contract, operation supervisor, the SQLite adapter, and export encoders exist and are tested, and an unreleased development build of the SQLite workbench is wired through IPC to the native core: read-only connect, browse, bounded queries with cancel, native-dialog CSV/NDJSON export, menus, palette, context menus, offline help, a natively gated write path with OS confirmation dialogs, local drafts and activity history, display/raw/typed cell copy, and an Inspect value modal in this working tree. No packaged build or non-SQLite engine exists yet; do not add user-facing behavior for other engines or release-facing claims until the current milestone contract authorizes it.

Contributions are welcome in the implemented areas (renderer shell, native command layer, SQLite adapter, tests, documentation, accessibility) and in planning: specification review, synthetic fixtures, compatibility evidence, threat modeling, and reproducible low-spec benchmarks.

## Contribution principles

- Preserve local-first, no-account operation.
- Do not add telemetry, hosted services, remote assets, silent downloads, or default update checks.
- Keep data and schema content untrusted and credentials out of renderer/log state.
- Preserve each engine's native semantics.
- Bound memory, disk, concurrency, and IPC payloads.
- State unsupported behavior instead of approximating it.
- Update public behavior documentation and tests in the same change.

## Sensitive-data rule

Keep personal names, personal email addresses, local usernames, machine names and local file paths out of commits, branch names, PRs and attachments. Use a public contributor identity and a privacy-preserving email address. Check your Git identity before signing off.

Never include real production data, credentials, tokens, private keys, certificates with private material, full connection URIs, hostnames that reveal a private environment, screenshots containing data, or unredacted diagnostic bundles. Use synthetic fixtures and sanitized examples.

## Proposing work

Small documentation corrections may go directly to a pull request. For product behavior, architecture, storage, security, networking, credentials, releases, compatibility, or a new dependency:

1. Open an issue describing the user problem.
2. Name affected engines and versions.
3. State offline, privacy, accessibility, and low-spec impact.
4. State explicit non-goals and unsupported variants.
5. Propose acceptance fixtures and rollback/removal behavior.
6. Wait for maintainer agreement before a large implementation.

## Pull requests

Before opening or updating **every** pull request, save the exact proposed title and body together in a temporary text file outside the checkout. Run this from the branch you intend to push. Set `target` to the current target branch ref and `draft` to the text file.

```sh
base=$(git merge-base "$target" HEAD) && make privacy-pr BASE="$base" PR_TEXT="$draft"
```

This checks the branch name, committed tree, outgoing commits and draft locally. Repeat after any edit. Read the final GitHub text for identifying details that pattern matching can miss, such as a name in ordinary prose. Inspect screenshots, logs, attachments and metadata manually. Use a trusted checkout and review any changes to the checking tools independently. Stop on a finding or an incomplete check. A local Git hook cannot inspect text entered directly on GitHub.

A pull request should be small enough to review independently and include:

- The user outcome and scope.
- Tests or evidence proportional to the risk.
- Engine/version applicability.
- Documentation updates.
- Security/privacy/performance impact.
- Any new network endpoint or persisted field.
- A Developer Certificate of Origin sign-off (`git commit -s`).

The author should not be the only reviewer for release-critical behavior. Passing automated checks does not replace functional review.

Do not add "Made with Cursor", `Co-authored-by: Cursor`, or any Cursor/agent trailer to commits or pull requests. The `commit-msg` hook removes those lines. Install the [local Git hooks](docs/development/local-setup.md#git-privacy-checks) in every clone before contributing.

## Development setup

Follow [docs/development/local-setup.md](docs/development/local-setup.md). From a clean checkout:

```sh
npm install
make verify
```

`make verify` runs build, tests, typecheck, and the public boundary gates. It does not require any gitignored local files.

## Community standards

Participation is governed by [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md). For support, see [SUPPORT.md](SUPPORT.md). Report vulnerabilities privately through [SECURITY.md](SECURITY.md).

