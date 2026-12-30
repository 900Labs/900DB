# Release process

No release pipeline exists yet. M4 will implement this policy as protected, reproducible automation.

## Experimental prereleases

Experimental builds can proceed without Apple or Windows signing credentials or access to older hardware. The first alpha targets SQLite on Apple Silicon Macs only.

- Prepare a [source archive](#local-source-archives) from the reviewed revision. Run `make verify` and check the build from the extracted archive. Record the revision, version, tested workflows, OS, architecture, known issues and checks still pending.
- A macOS disk image is optional. Label it **unsigned and unnotarized** beside the download. Test the exact package on available hardware, including launch after ejecting the image. Report clean-account and downloaded-file behavior separately. If macOS blocks launch, leave its protections enabled and use the [source build](local-setup.md).
- Provide SHA-256 checksums for the exact archive and any binary. A matching checksum confirms the bytes match the reference value. It cannot authenticate the publisher.
- Review privacy and safety before publication. Stop on a failed or incomplete privacy check or an unresolved critical or high-severity safety issue. Obtain human release approval for the exact files. Recommend disposable databases for evaluation.

## Repository privacy

Run `make privacy-history` from a complete, trusted clone of each proposed branch before sharing Git history. Check all intended refs and their names, contributor identities, messages and binary assets. The checker inspects only the selected ancestry. Review other repository content, release attachments and generated artifacts separately. Stop if a check fails or cannot finish.

An archive contains a selection of one tree. Deleting a file in a later commit or excluding it from the archive leaves its earlier versions in Git history. When starting with a fresh source snapshot, retain the licenses, notices and contributor credit, then verify the exact new history in isolation.

## Package versions

Check the [v0.1.0-alpha.1 release page](https://github.com/900Labs/900DB/releases/tag/v0.1.0-alpha.1) for download availability and known limits. A version in the source tree alone cannot establish availability.

Run `python3 -B scripts/check_release_version.py` from the repository root. The npm package and lockfile, Rust workspace and local packages, Cargo lockfile and Tauri configuration must agree on the full release version. Keep the leading `v` for release labels.

For `v0.1.0-alpha.1`, the full version is `0.1.0-alpha.1`. The app stores it as `DB900DBReleaseVersion` in its property list. Finder can show just `0.1.0` because [Apple’s short version](https://developer.apple.com/documentation/bundleresources/information-property-list/cfbundleshortversionstring) is numeric. The separate [build number](https://developer.apple.com/documentation/bundleresources/information-property-list/cfbundleversion) starts at `1`. Increment it for each new candidate build. Identify a particular test image by its SHA-256 as well as its full version and build number.

The npm macOS package command checks the newly built app against the source versions and compares the executable’s deployment target with its property list using `xcrun vtool`. The deployment target is a build setting. Only qualification tests establish OS support. To check a copy, run `python3 -B scripts/check_release_version.py --app target/release/bundle/macos/900DB.app` and repeat with the installed copy. Verify the app identity and both numeric fields against the sources. A matching version does not establish signing or notarization.

## Local macOS app privacy

For a native test build, run `make help-embed` and `npm run tauri -- build --bundles app --no-sign` from the repository root. See [local setup](local-setup.md) for prerequisites. The npm command remaps Rust paths for this checkout, the build output, Cargo registry sources and Cargo Git checkouts. It checks the newly written app before reporting success. Look for `app privacy: ok` and the executable SHA-256. Both commands require a complete scan report and independently compare its digest with the executable on disk.

After copying the app, repeat the check on that exact copy. For the default output, run

```sh
make privacy-app APP=target/release/bundle/macos/900DB.app
```

The check reads the executable, property list and icon. It searches raw bytes for selected home, temporary, build and toolchain paths, local account and machine names and private project markers in UTF-8 and both UTF-16 byte orders. A match, missing or unexpected member, link, unreadable file or incomplete check fails the command. The scanner reports no matching text or local paths. Keep failed bundles and build logs private. Check the build environment and rebuild from clean sources before testing again.

This check covers the local unsigned three-file app layout. Direct Cargo or Tauri CLI calls bypass the npm wrapper. Custom layouts can fail the check. It cannot certify compressed data, arbitrary secrets, extended attributes, signed packages or installers. Inspect metadata and every final distribution artifact separately. Passing this check does not authorize distribution.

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

These checks apply to stable release candidates. An experimental prerelease establishes no platform or hardware support.

- Verify platform signatures and macOS notarization for the applicable distribution packages.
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
