# Privacy policy

Effective December 28, 2026 · Better Search 2.0 for Windows, the optional CLI and the project website

## On your computer

Better Search indexes filenames, folder paths and metadata such as file sizes, timestamps, drive identifiers and NTFS change positions. It searches locally. The project operates no search server and includes no advertising, analytics or automatic crash reporting.

- **Index and preferences.** The desktop and CLI share `%LOCALAPPDATA%\BetterSearch`. This directory can contain the SQLite index, saved queries, favorites, exclusions, display settings, locks, previous caches and scan diagnostics. Better Search does not encrypt these files. Anyone with access to them may be able to read indexed names, including protected paths discovered by an elevated scan. Removing a file or adding an exclusion may leave old metadata until refresh or rebuild.
- **File contents.** Previews read the selected file using local decoders. Duplicate comparisons read candidate files. The filename index does not store the contents of those files. Opening files can start other applications. Accessing network or cloud-backed locations can involve your file provider.
- **System activity.** The app reads process names, executable paths, IDs, icons and resource counters for its local dashboard. Activity and I/O statistics are held in memory. Copy commands place the chosen data on the Windows clipboard. Windows clipboard history or sync may retain it.

## Network requests and third parties

Selecting **Update** contacts the GitHub API and, if an update is available, GitHub’s download infrastructure. These requests include network information such as your IP address and a user agent containing the app version. Better Search does not send your queries, index, file contents or process list to the project or the signing provider.

The [website](https://fahadarfin.github.io/Better-Search-2.0/) serves static files without project analytics or tracking cookies. [GitHub Pages logs IP addresses for security](https://docs.github.com/en/pages/getting-started-with-github-pages/what-is-github-pages). Visits, downloads and issue reports are subject to the [GitHub Privacy Statement](https://docs.github.com/en/site-policy/privacy-policies/github-general-privacy-statement). Public issues and attachments can be read by anyone. Remove identifying paths and screenshots before posting.

Windows, file providers and applications you open may handle data independently. See the [Microsoft Privacy Statement](https://privacy.microsoft.com/en-us/privacystatement). SignPath is a release build integration, with no runtime connection from the app. Its [privacy policy](https://signpath.io/privacy-policy) covers its services.

## Retention and removal

Local data remains until you remove it or the app replaces it. To uninstall, close the desktop and CLI, remove the portable executables and versioned backups, and delete `%LOCALAPPDATA%\BetterSearch` if you also want to remove the index and preferences. This clears saved searches and favorites. Copies in backups, Windows history or the Recycle Bin may remain.

For questions, contact [FahadArfin](https://github.com/FahadArfin) through the [project issue tracker](https://github.com/FahadArfin/Better-Search-2.0/issues) without including private data. Changes to this policy appear in its [revision history](https://github.com/FahadArfin/Better-Search-2.0/commits/main/PRIVACY.md).
