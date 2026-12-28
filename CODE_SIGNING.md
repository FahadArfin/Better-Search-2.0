# Code signing policy

**Current status** · Windows previews through v0.4.19 are unsigned. The project is seeking free signing through the SignPath Foundation. The integration is staged. Check each [release](https://github.com/FahadArfin/Better-Search-2.0/releases) for its signing status.

For releases approved and signed under the program, the attribution is “Free code signing provided by [SignPath.io](https://signpath.io/), certificate by [SignPath Foundation](https://signpath.org/).” This attribution does not imply approval of existing builds.

## Responsibility

| Role | Member | Responsibility |
| --- | --- | --- |
| Author and committer | [FahadArfin](https://github.com/FahadArfin) | Maintains the source and release workflow |
| Reviewer | [FahadArfin](https://github.com/FahadArfin) | Reviews external contributions before merge |
| Signing approver | [FahadArfin](https://github.com/FahadArfin) | Checks each candidate and approves or rejects signing manually |

This is a single-maintainer project. All team members must use MFA for GitHub and SignPath access. The maintainer must follow the [Foundation conditions](https://signpath.org/terms), investigate reported incidents and suspend signing if the build or credentials may be compromised.

## Release controls

1. Only the [Windows workflow](.github/workflows/windows.yml) on the official repository’s `main` branch can submit release artifacts. Pull requests run checks without signing access.
2. GitHub-hosted Windows runners build from the pinned Rust toolchain and lockfile after formatting, lint and test checks. Signing covers only the project’s `better-search.exe` and `bs.exe`. The product name must be Better Search 2.0 and versions must match the release.
3. Before approval, review the source changes, dependencies, workflow changes, build provenance, filenames and version. Reject unexpected artifacts or untrusted builds. A submission token must never grant approval rights.
4. When signing is enabled, the workflow must wait for approval, validate both returned Windows signatures and their expected publisher, and produce SHA-256 checksums from the final files. A failed signing request must stop publication. Unsigned previews must be labeled explicitly.

## Verify a download

Use the assets on the official release page. In PowerShell, compare the file hash with the matching entry in `SHA256SUMS.txt`. For a signed release, check for a valid Authenticode signature and compare the signer with the publisher named in the release notes.

~~~powershell
Get-FileHash .\better-search.exe -Algorithm SHA256
Get-AuthenticodeSignature .\better-search.exe | Format-List Status, SignerCertificate
~~~

The current updater checks GitHub’s release size and SHA-256 digest. It does not enforce publisher identity. A matching checksum alone cannot establish who signed a file.

[Privacy policy](PRIVACY.md) · [Signing configuration](.github/SIGNPATH.md)
