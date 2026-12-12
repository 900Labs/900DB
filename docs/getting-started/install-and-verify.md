# Install and verify

The **Early Development Preview** runs from source. There are no packaged installers yet. Follow [Run from source](../development/local-setup.md#run-from-source) and [First connection](first-connection.md) to try SQLite with disposable data.

## Planned packaged releases

Each release page will provide:

- Named packages for Windows x64, macOS Intel and Apple Silicon, and supported Linux x64 formats.
- A versioned offline English documentation archive.
- `SHA256SUMS.txt` and a detached signature.
- SPDX and CycloneDX SBOMs.
- Build provenance and release notes.
- Explicit code-signing/notarization status.

Installation instructions will include copyable, native checksum commands for PowerShell, macOS, and Linux. The release process must verify that every documented package exists exactly once, is non-empty, and corresponds to the source tag before publishing checksums.

Unsigned or unnotarized builds must say so prominently; documentation must not tell users to bypass operating-system warnings without explaining the risk and provenance check.

See [release artifacts](../reference/release-artifacts.md).

