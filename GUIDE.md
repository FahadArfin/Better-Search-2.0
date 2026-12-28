# Better Search 2.0 user guide

[Downloads and overview](README.md)

## First run

Launch **better-search.exe** as a normal user. The portable preview is unsigned. Select **Refresh** to review the drive letters and build the live index. Rebuild older indexes once for Storage and allocation data. A rebuild uses temporary disk space and keeps the previous snapshot available until replacement.

After startup, **Refresh** first checks whether the existing index can catch up from the NTFS journals. If so, it reads changes immediately. If the journals have expired, the indexed roots differ from the current fixed drives, or exclusions have changed, it explains why and asks before replacing the index. Confirming a rebuild scopes the index to the listed fixed drives, including when the previous index covered only specific folders. **Settings → Full rebuild** forces this confirmation. To keep elevated NTFS coverage, use the dedicated elevated rebuild option instead. Selection, scrolling, sorting and later pages can defer visible refresh. Repeat a query to refresh the view.

## Background I/O

- **Settings → SSD-friendly mode** is on by default in v0.4.18. Starting in v0.4.20, the minimum active interval is 60 seconds. Idle checks back off to 2, 4, 8 and 15 minutes. After each check, the app also waits about 206 seconds per decimal MB written since the previous check, up to one hour. This targets 420 MB per day to leave room under 500 MB. Heavy use can delay new results. During long waits, a worker checks journal headers every minute and can catch up early if a quarter of the retained history has accumulated. This is a pacing target. Startup, elevated helpers, rebuilds, manual refreshes, heavy file churn and journal pressure can exceed it. Turn it off for a 5–60 second interval. Errors retry after five minutes. Refresh bypasses the delay.
- **Settings → Read / write activity** shows Windows process transfer totals since launch, journal checks, committed index batches and the latest check status. Up to five frequently changed folders appear with approximate counts of batches that changed their indexed data. These counts do not measure bytes per folder. No folders are automatically excluded. These numbers include cached and non-disk transfers. Separate CLI and elevated rebuild processes have their own counters. The app keeps these statistics in memory.
- The indexer reuses a 256 KiB journal buffer and combines up to 64 blocks per batch, stopping at the first block boundary with at least 2,048 distinct parent references. It checks each affected parent once per batch, skips identical metadata and avoids rewriting unchanged storage totals. Large individual directories and subtree moves can still require more time and memory.
- Checks with no indexed changes usually keep progress in RAM. Real edits and occasional progress checkpoints save the journal position to limit replay. A restart can safely replay uncommitted progress while Windows retains those records. The app never starts a full rebuild automatically.
- One desktop per profile can run starting with v0.4.18. Close older builds when switching. System sampling pauses while minimized.

### Measure a day locally

With the desktop running, use PowerShell from the source checkout. The optional sampler takes one reading per minute for 24 hours and exits early if the selected process closes. It prints cumulative counters since that process started. Subtract the first row from the last to measure the observed interval. A final state of `closed` means the session ended early. The CSV contains time, byte and operation counters, memory and state. It contains no paths or queries.

```powershell
cargo build --release --locked --example io_watch
$desktop = Get-Process -Name better-search
& "$((cargo metadata --no-deps --format-version 1 | ConvertFrom-Json).target_directory)\release\examples\io_watch.exe" $desktop.Id 86400 > day.csv
```

### Controlled write test

On Windows 11, we started v0.4.17 and a local release build of v0.4.18 with independent temporary profiles. Each indexed 500 empty files on NTFS. After startup both indexed a new one-byte file. We then measured each desktop with Windows process I/O counters over two consecutive intervals of about 64 seconds each.

| Workload | v0.4.17 reads / writes (bytes) | v0.4.18 reads / writes (bytes) |
| --- | ---: | ---: |
| Append one byte each second for 54 seconds, then wait 10 seconds | 878,128 / 662,288 | 86,148 / 66,124 |
| Reapply the same timestamps each second for 56 seconds, then wait 8 seconds | 214,708 / 220,012 | 16,516 / 0 |

Both indexes reported the final 55-byte length. The tradeoff is update delay. The newer desktop combined writes that the earlier version processed across multiple checks. These short runs measure the desktop process only. The program generating changes ran separately. A full-drive workload, active System view, large folder moves or rebuilds can produce very different results. This test cannot establish daily SSD wear or a daily write limit.

## Updating the desktop app

**On v0.4.1 and earlier**, close Better Search and download the Windows executable from the README once. Run it from a folder you can write to. Your index, saved searches and settings stay in the same user profile.

**Starting with v0.4.2**, click **Update** above Settings in the full sidebar. This checks GitHub on demand. If a newer numbered release is available, including previews, Better Search downloads it, verifies the byte count and SHA-256 from GitHub, waits for index writes and restarts. The app reports **Up to date** if there is nothing to install. No update service runs in the background. Update the optional **bs.exe** CLI separately.

The updater trusts this repository and GitHub over HTTPS. The checksum verifies the published file, not the identity of its publisher. These builds are unsigned. The old executable stays beside the app with a versioned .bak suffix. If launching the replacement fails, the updater attempts to restore it. To roll back manually, close Better Search, move the new executable aside, and rename the backup to the original filename.

## Controls

| Action | Control |
| --- | --- |
| Switch between the main window and an always-on-top launcher | Ctrl+Alt+Space while running, or the arrow icon beside Search |
| View keyboard shortcuts | Settings → Shortcuts |
| Focus search / clear input | Ctrl+F / Esc |
| Select / open a result | Down / Enter or double-click |
| Show in Explorer / properties | Ctrl+Enter / Alt+Enter |
| Copy a selected path / copy an item for Explorer | Ctrl+C / Ctrl+Shift+C |
| File actions including Open with | Right-click a result or use the Menu key |
| Request deletion | Delete, then review the confirmation and any Windows warnings |
| Preview the selected file | F3 |
| Save or remove a query | Ctrl+D |
| Pin or unpin a path | Ctrl+B |
| Open saved searches, favorites or duplicates | Settings |
| Change palette, cache, exclusions or compression | Settings |

The launcher needs an available system hotkey. Choose Graphite, Midnight or Sea glass. The sidebar header switches between the full window and compact mode. Animation follows the Windows motion setting.

**Preview** shows the filename, modification date and size above the contents. It displays up to 64 KiB of UTF-8 or BOM-marked UTF-16 text, extracts text from DOCX and DOCM without running macros, and uses Windows decoders for common images and the first page of PDFs. Image format support depends on installed codecs. The image and PDF limit is 128 MiB, with a 64-megapixel limit for decoded images. Word previews accept files up to 16 MiB with up to 2 MiB of main document XML. Offline files, reparse points and unsupported formats may be unavailable.

**Video** starts on demand. Press Play or use Space with the results or player focused to play or pause. Double-click the picture to toggle fullscreen. Esc returns to Preview. Move over the video to show the controls. They fade out when you leave or after two seconds of inactivity. Use the timeline to seek, the Play/Pause button to pause or resume, and the speaker button to mute or restore the last volume. Drag the volume slider for finer adjustments. The diagonal arrows expand the video alongside the search results or return it to the regular preview width. Changing selection, closing Preview or leaving Search stops playback. Local MP4, M4V, MOV, MKV, AVI, WebM, WMV, MPEG and transport stream support depends on Windows Media Foundation and the installed codecs. No external player or FFmpeg installation is required.

**Duplicates** compares a selected nonempty file byte for byte against local same-size candidates across the live index in 32 KiB chunks. Comparison is opt-in, skips unavailable files and does not delete anything. Results reflect the state of files during comparison. Changing files or incomplete coverage can affect matches.

## Search examples

| Query | Results |
| --- | --- |
| report ext:pdf,docx | Reports in either format |
| drive:E type:video min:1gb | Large videos |
| path:downloads days:7 sort:new | Recently modified downloads |
| type:folder project | Folder names containing project |
| type:code sort:size | Source files, largest first |
| ~workspcae | Substrings within one typo of workspcae |
| mft:kernel32.dll | Compatibility prefix for the same live index |

Regular filters are separated by spaces. Other options include max:500kb and sort:name. Size units use powers of 1024. Categories include file, folder, image, document, audio, video, archive and code. Fuzzy search accepts 3–255 characters and allows one substitution, insertion, deletion or adjacent transposition. Six or more characters use trigram candidates. Shorter fuzzy terms may scan the entire database.

## Storage and processes

**Storage** shows disk usage for all indexed drives. The top strip shows a letter and usage bar for each fixed drive, including drives outside the index. Capacity bars turn blue at 50%, orange at 75% and red at 90%, with green for lower usage. Choose Chart or List to expand either panel, or Split to restore both. Switch between Rings, Bars and Treemap without leaving your current folder. The bar chart compares the visible items and their largest subfolders against the largest visible item. Percentages are shares of the current total. Parent and child rows overlap in coverage. Hover a slice to see the name, size and share. The inner ring shows the current level. The outer ring gives direct access to large subfolders of up to eight parents, with gray segments for the remaining space. Click a breadcrumb to jump back, use Backspace or the center to move up one level, or switch to Treemap for a rectangular view. Click a drive or folder in the map to drill down. In List or Split, click a folder row to expand or collapse it in place. Click a file to reveal it in Explorer. Scroll with the wheel, scrollbar, arrow keys, Page Up, Page Down, Home or End. Click Name, Size or Modified to sort siblings. Share is relative to the immediate parent. Modified is the indexed timestamp of the individual file or folder.

List shows recursive file, folder and item counts for new indexes. Older indexes show direct counts in the columns marked "here" until the next full rebuild. The tree loads visible rows in 64-entry blocks. While branches are expanded or the tree is scrolled, automatic navigation resets are deferred. Use the Storage refresh icon to reload the latest indexed totals and collapse the tree. Open Settings in the sidebar to choose On disk (estimated allocation) or Logical (file length). The choice is saved for future sessions. Totals are per indexed path. Hard links, hidden files, exclusions and filesystem overhead can cause differences from the drive usage bars.

**System** samples every two seconds while active. Each chart shows up to one minute of history on a 0–100% scale. Related processes appear under one expandable app row. The number in parentheses counts the processes in that group. Click the row to see individual executable names and PIDs. Click a chart or column to rank apps and their members by CPU, RAM, GPU or VRAM. Press Ctrl+F to filter by app or executable name. A numeric filter finds individual PIDs. Grouping uses the executable path and parent relationships for bundled helpers and WebView processes. It is an estimate. Unreadable processes stay separate. Totals sum available CPU, working sets and dedicated memory. GPU is the busiest engine after combining member usage on each engine. Scroll with the wheel, scrollbar or Page Up and Page Down. Click a row to highlight it. Protected processes stay listed with dashes for unavailable readings. RAM shows the working set. GPU shows the busiest reported engine. VRAM shows dedicated memory across adapters. Shared allocations can appear in multiple processes, so summing rows can exceed the system total. Gradients reflect load, with warmer colors for higher usage. Visible rows load small icons from local executables when available.

Right-click a System row for **Pause**, **Resume**, **End task**, **Open file location**, **Copy file path**, **Copy process ID** or **Properties**. A group targets the listed members together. Expand it and choose an individual PID to act on just that process. Ending a task is forceful and can lose unsaved work. The confirmation defaults to No. Protected processes, critical tasks, other desktop sessions, the desktop shell and Better Search itself are excluded from control. Windows permissions still apply.

Pause requires Windows 11 process-state support. An amber pause mark means Better Search holds a pause for that process or at least one group member. Right-click again to release it. Closing Better Search releases its pauses. Pausing can make dependent apps unresponsive and does not free the paused app's RAM.

## One live NTFS index

**Settings → Rebuild live index from NTFS (UAC)** launches an elevated indexer on fixed NTFS volumes. Both rebuild methods replace the same index-v2.sqlite and use journal updates. Run the main desktop normally. Only use the elevated scan on drives you administer. Protected names can be visible to the account that owns the database. An exclusion requires a rebuild to remove existing entries.

The context menu opens files through Windows associations. Only open trusted items. Delete asks for confirmation and requests recycling with a warning if Windows cannot recycle the item. Check the full path and any prompts before continuing.

## Optional CLI

~~~powershell
.\bs.exe index "$HOME\Documents" "$HOME\Downloads"
.\bs.exe status
.\bs.exe sync
.\bs.exe find "project report ext:pdf"
.\bs.exe find "~workspcae"
.\bs.exe duplicates "C:\Data\example.zip"
.\bs.exe cache 1
.\bs.exe compress on
.\bs.exe exclude "C:\Data\Cache"
.\bs.exe bench
~~~

Each index command replaces the live index. Use non-overlapping roots. The exclude command toggles an absolute directory and requires rebuilding for full effect. Close the desktop before changing compression with the CLI. The GUI compression preference applies at the next rebuild. In an elevated terminal, **bs.exe mft C:\ E:\** rebuilds the live index for those drives.

## Storage and memory

- Both executables use %LOCALAPPDATA%\BetterSearch. Names, paths, metadata, favorites and saved queries are stored locally without encryption. Close both programs before clearing index-v2.sqlite. Earlier releases may leave unused files.sqlite and mft.sqlite caches.
- [Batched directory metadata](https://learn.microsoft.com/en-us/windows/win32/api/winbase/ns-winbase-file_id_both_dir_info) lets the normal scanner store parent paths once. It skips inaccessible entries, invalid Unicode names, link-like reparse subtrees and its own database folder. A skipped directory can represent many files.
- [SQLite FTS5](https://sqlite.org/fts5.html#the_trigram_tokenizer) accelerates literal substring queries from three characters. Shorter literal terms scan names with ASCII case folding. Path-only queries, compound sorts and deep pages can be slower.
- The [SQLite cache target](https://sqlite.org/pragma.html#pragma_cache_size) defaults to 1 MiB per reader. Live updates use twice the setting and builds use four times it. GUI options range from 1–8 MiB and the CLI accepts 1–32 MiB. Windows file caching, large changed directories, temporary buffers and native controls are additional memory. These settings do not cap total process RAM.
- NTFS compression is attempted by default for regular rebuilds. Unsupported volumes retain an uncompressed database. Search opens empty. A sidebar drive scopes your next query without putting a drive token in the text box. Filters includes type, size, date and sorting options. The desktop list loads 200 rows at a time as you scroll and keeps at most three batches. Right-click a result for Show in folder. Windows supplies file icons by extension, with distinct badges for common formats and fallbacks. No service continues after exit.

## Earlier search and indexing measurements

Rust 1.101.0 release builds on a Windows PC with two mounted fixed NTFS drives. The index continued to change between measurements.

| Measurement | Observed |
| --- | ---: |
| Unified NTFS scan | 7.41 million entries in 205.2 s |
| Sampled peak indexer working set | 23.3 MiB |
| Desktop working set after startup sync | 17.2 MiB |
| Peak desktop working set in the search run | 31.3 MiB |
| Query execution in 19 desktop searches | 1.1–32.2 ms |
| Input to updated result status | 61–98 ms |

The warm desktop run included the typing delay and alternated control queries with filename, filter, fuzzy and sort searches. Timings exclude final painting. Cold reads, journal catch-up, deep pages and large directories can take longer. Separate checks covered cross-drive duplicate detection, binary preview and live create, rename and deletion. These observations are specific to this workload.

## Build on Windows

Install rustup with MSVC and Visual Studio C++ Build Tools. Rust 1.101.0 is pinned and SQLite is bundled.

~~~powershell
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked --release
cargo build --locked --release
.\target\release\better-search.exe
~~~

## Publishing a preview

Bump the three-part version in Cargo.toml, refresh Cargo.lock and update the download links in README.md and docs/index.html together. A push to main runs Windows checks. If the matching version tag is unused, the release job publishes the verified build and checksums as a GitHub prerelease. Existing tags are left untouched. Pull requests and other branches only run verification. Run the optional online smoke test with **cargo test --locked --release --bin better-search github_download -- --ignored**.

Projects studied for interaction and indexing ideas include [FSearch](https://github.com/cboxdoerfer/fsearch), [fd](https://github.com/sharkdp/fd), [Lisdir](https://github.com/enricoottavoita/lisdir) and [Arama](https://github.com/mahmutka/arama).
