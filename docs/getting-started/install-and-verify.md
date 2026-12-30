# Install and verify

The **Early Development Preview** runs from source. There are no packaged installers yet. Follow [Run from source](../development/local-setup.md#run-from-source) and [First connection](first-connection.md) to try SQLite with disposable data.

## Experimental SQLite previews

The first target is `v0.1.0-alpha.1` for macOS on Apple Silicon. Use only a disposable copy of a database. Keep your original and backups elsewhere. Windows, Intel Macs and Linux are outside this first preview.

**The planned Mac disk image is unsigned and has no Apple notarization.** macOS may refuse to open it. If you see a security warning or your organization blocks the app, stop. Leave security settings in place. You can instead review the source for that version and follow [Run from source](../development/local-setup.md#run-from-source). See [Apple’s guidance on downloaded apps](https://support.apple.com/en-us/102445).

For a published preview, get the named file and `SHA256SUMS.txt` from the same official release. To check a file on macOS, type `shasum -a 256` in Terminal, add a space, drag the file into the window and press Return. Compare the entire result before the filename with the corresponding entry. Stop on a missing or different hash. A match checks the bytes against the list. An unsigned checksum cannot establish who published the file.

If the image opens normally, copy 900DB into your account’s Applications folder, eject the image and open the copy. Never replace an existing installation during a preview test. Check that the app starts disconnected, then use [First connection](first-connection.md) with a disposable SQLite database.

Any future unsigned Windows preview can trigger a [SmartScreen warning or Smart App Control block](https://learn.microsoft.com/windows/apps/package-and-deploy/smartscreen-reputation). Keep those protections enabled too.

## Planned packaged releases

Stable release pages will list these items.

- Named packages for Windows x64, macOS Intel and Apple Silicon, and supported Linux x64 formats.
- A versioned offline English documentation archive.
- `SHA256SUMS.txt` and a detached signature.
- SPDX and CycloneDX SBOMs.
- Build provenance and release notes.
- Explicit code-signing/notarization status.

Installation instructions will include copyable, native checksum commands for PowerShell, macOS, and Linux. The release process must verify that every documented package exists exactly once, is non-empty, and corresponds to the source tag before publishing checksums.

Identify any unsigned or unnotarized file before download. Never ask users to disable operating-system protections.

See [release artifacts](../reference/release-artifacts.md).

