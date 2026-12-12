# Release process

No release pipeline exists yet. M4 will implement this policy as protected, reproducible automation.

## Repository privacy

Run `make privacy-history` from a complete, trusted clone of each proposed branch before sharing Git history. Check all intended refs and their names, contributor identities, messages and binary assets. The checker inspects only the selected ancestry. Review other repository content, release attachments and generated artifacts separately. Stop if a check fails or cannot finish.

An archive contains a selection of one tree. Deleting a file in a later commit or excluding it from the archive leaves its earlier versions in Git history. When starting with a fresh source snapshot, retain the licenses, notices and contributor credit, then verify the exact new history in isolation.

## Local source archives

From a reviewed Git checkout, create a local source tar and verify it in an empty directory. Use a new destination name and keep the output outside the checkout.

```sh
work=$(mktemp -d)
python3 scripts/package_source.py --archive "$work/source.tar"
mkdir "$work/source"
tar -xf "$work/source.tar" -C "$work/source"
cd "$work/source"
npm ci
make verify
make docs
```

The builder reads both the file list and `scripts/package-allowlist.txt` from the Git tree at `HEAD`. It omits uncommitted changes, checks required inputs and compares the tar members with the selected regular files. Exclusions take precedence. Check the dependencies in [local setup](local-setup.md) first. Installing missing build dependencies can require network access.

The archive contains source and synthetic tests. Installer creation, signing, privacy review and publication require separate checks.

## Candidate gates

- All supported engine/version capability fixtures green twice from clean runs.
- Critical desktop E2E has no quarantine.
- Performance budgets pass on the qualification hardware.
- Keyboard/screen-reader/zoom and offline documentation review complete.
- Packaged-app privacy capture shows no unexpected egress.
- Install, launch, uninstall/reinstall, profile migration/recovery, and rollback path tested per platform.
- No unresolved critical/high credential, unintended-write, export-corruption, data-loss, or release-chain issue.
- Public docs, compatibility matrix, checksums, SBOM, provenance, and signing status agree with artifacts.

## State migration and rollback

Before app-state migration, create an atomic versioned backup. Migrations are versioned, idempotent, and crash-tested. A failed first launch enters recovery mode without automatic database connection. Keep current and two prior signed installers and document whether N-1 rollback is supported or requires restoring the saved profile backup.

900DB never migrates or upgrades a user's database server automatically.

## Update policy

MVP uses manual downloads. A post-MVP updater must use signed metadata/artifacts, protect against rollback/replay, be disabled by default, show size/version before download, and retain a manual offline path.

## Human release decision

A named human release owner reviews the complete evidence ledger and signs the release checklist. Green CI cannot authorize a release by itself.

