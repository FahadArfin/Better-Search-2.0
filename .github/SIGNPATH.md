# Activating SignPath

The [Windows workflow](workflows/windows.yml) defaults to `unsigned-preview`. An application or a successful unsigned build does not grant signing access.

1. After Foundation acceptance, enable MFA on GitHub and SignPath. Set up the authorized project, restrict the GitHub integration to this repository and use [GitHub-hosted build verification](https://docs.signpath.io/trusted-build-systems/github). Restrict origin to `FahadArfin/Better-Search-2.0`, `refs/heads/main` and the Windows release workflow.
2. Configure a ZIP artifact with exactly two required files at the root, `better-search.exe` and `bs.exe`. Apply Authenticode with timestamping to each. Require the matching original filenames, product name `Better Search 2.0` and the same release version on both. Require manual approval by the [designated approver](../CODE_SIGNING.md).
3. Create a submitter-only API token. In GitHub Actions secrets, set `SIGNPATH_API_TOKEN`. Never put the token in a repository variable, issue, build log or chat.
4. Create Actions variables `SIGNPATH_ORGANIZATION_ID`, `SIGNPATH_PROJECT_SLUG`, `SIGNPATH_SIGNING_POLICY_SLUG`, `SIGNPATH_ARTIFACT_CONFIGURATION_SLUG` and `SIGNPATH_PUBLISHER_SUBJECT`. Obtain the exact expected signer certificate subject from the verified provider configuration. It must match Windows PowerShell's `SignerCertificate.Subject` representation.
5. Review and commit the change from `SIGNING_MODE: unsigned-preview` to `SIGNING_MODE: signpath` with a new release version. Verify the run and approve the request in SignPath within the configured hour. Missing configuration, rejection, timeout or invalid signatures must stop publishing. Investigate failures before retrying.
6. Verify both downloaded assets, timestamp, publisher, version and hashes. Update the status on the website, README and signing policy for the first signed release. Keep older unsigned releases labeled.

[Foundation terms](https://signpath.org/terms) · [Action inputs](https://github.com/SignPath/github-action-submit-signing-request/blob/v3.3/action.yml)
