# Release artifacts

## Experimental prereleases

Check the [v0.1.0-alpha.1 release page](https://github.com/900Labs/900DB/releases/tag/v0.1.0-alpha.1) for availability and limitations. The experimental SQLite preview targets Apple Silicon Macs. The optional disk image is **unsigned and unnotarized**. Keep security protections enabled. See [Install and verify](../getting-started/install-and-verify.md#experimental-sqlite-previews).

For build 2, look for these filenames.

- `900DB-v0.1.0-alpha.1-source-build2.tar`
- `900DB-v0.1.0-alpha.1-macOS-arm64-build2-unsigned.dmg`
- `manifest.json` with the source tree ID and package hashes
- `RELEASE_NOTES.md` with the test environment and known limits
- `SHA256SUMS.txt` covering the four files above

## Stable releases

The planned stable set is

```text
900DB_<version>_windows_x64_setup.exe
900DB_<version>_windows_x64_offline_setup.exe
900DB_<version>_macos_aarch64.dmg
900DB_<version>_macos_x64.dmg
900DB_<version>_linux_x64.AppImage
900DB_<version>_linux_amd64.deb
900DB_<version>_docs_en.zip
SHA256SUMS.txt
SHA256SUMS.txt.sig
900DB_<version>.spdx.json
900DB_<version>.cyclonedx.json
900DB_<version>.intoto.jsonl
RELEASE_NOTES_<version>.md
```

The exact Linux formats may change after M0 compatibility evidence. The offline Windows artifact includes or accompanies the large WebView2 offline runtime and must state its complete size.

## Release truth

For stable releases, verify all of the following.

- Packages are built natively on their target OS/architecture where required.
- Code-signing/notarization status is explicit.
- The artifact-set validator rejects missing, empty, duplicate, stale, or unexpected files before checksum generation.
- Checksums, SBOMs, provenance, source tag, and release notes refer to the same version and commit.
- The core offline docs archive has no remote runtime dependency.
- Install, launch, uninstall/reinstall, and profile recovery are smoke-tested on supported targets.

See the [release process](../development/releases.md).
