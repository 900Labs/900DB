# Release artifacts

## Experimental prereleases

The first SQLite preview targets Apple Silicon. A release can provide a versioned source archive, release notes and `SHA256SUMS.txt` while a desktop package is unavailable. An optional macOS DMG must be labeled **unsigned and unnotarized** in the notes, with `unsigned` in the filename. Include the build number, exact source revision and tested environment. Identify untested configurations and missing evidence explicitly. See [Install and verify](../getting-started/install-and-verify.md#experimental-sqlite-previews).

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
