# Better Search 2.0

Native Windows filename search in Rust. The search index lives on disk. The desktop app loads a page of 200 results and follows NTFS changes while open.

[Download the Windows x64 preview](https://github.com/FahadArfin/Better-Search-2.0/releases/tag/v0.2.0) · [Desktop executable](https://github.com/FahadArfin/Better-Search-2.0/releases/download/v0.2.0/better-search.exe)

![Better Search showing a sample library](preview.png)

## Getting started

1. Launch **better-search.exe** as a normal user. This portable preview is unsigned. Version 0.2 uses a new database and leaves v0.1 snapshots alone.
2. Choose **Index fixed drives** and check the drive list. Existing v0.2 indexes stay searchable during a rebuild. Leave enough space for both copies and temporary sorting files.
3. Type part of a filename or use the sidebar. Combine filters with a name as shown below. Double-click a result to select it in Explorer.
4. Check the status above the results. Live updates use a five-second polling interval and replay available journal records at startup. Rebuild if Windows has dropped older records or the app reports a journal gap. Drives without a readable journal require manual refresh.

| Search | Results |
| --- | --- |
| report ext:pdf,docx | Reports in either format |
| drive:E type:video min:1gb | Large videos on E |
| path:downloads days:7 sort:new | Recently modified downloads, newest first |
| type:folder project | Folders containing project in their name |
| type:code sort:size | Source files, largest first |

Filters are separated by spaces. Additional examples include max:500kb and sort:name. Size units use powers of 1024. File categories include file, folder, image, document, audio, video, archive and code. Press Ctrl+F to focus search, Esc to clear the input, Down to select a result, Ctrl+C to copy its path and Enter to reveal it.

### Command line

Download **bs.exe** to index selected folders or run diagnostics. Each index command replaces the entire snapshot. Use non-overlapping roots.

~~~powershell
.\bs.exe index "$HOME\Documents" "$HOME\Downloads"
.\bs.exe status
.\bs.exe sync
.\bs.exe find "project report ext:pdf"
.\bs.exe bench
~~~

Both programs share the unencrypted file at %LOCALAPPDATA%\BetterSearch\index-v2.sqlite. Its speed depends on the drive hosting Local AppData. The index contains names, directories, metadata and change checkpoints. No file contents are indexed or sent to a server. To clear the index, close both tools and delete that database. Version 0.1 used files.sqlite.

## Implementation and tradeoffs

- [Windows directory metadata](https://learn.microsoft.com/en-us/windows/win32/api/winbase/ns-winbase-file_id_both_dir_info) arrives in batches. The scanner stores directory paths once and maps NTFS references to directories. It works under the current user's permissions. No raw MFT access or privileged service is required.
- NTFS change records identify affected parent directories. The app compares those directories against the index, including additions, removals and moves. Very large folders and moved trees can temporarily increase memory and update time. The app may show stale results during updates or after a permissions change. Live refresh avoids moving the list under an active selection, a scrolled or later page, or an explicit sort. Repeat a search to refresh that view.
- [SQLite FTS5 trigrams](https://sqlite.org/fts5.html#the_trigram_tokenizer) accelerate substring matches of three or more characters. Shorter terms scan names with ASCII case folding. Extension and sort indexes cost extra disk space. Broad compound filters, very short rare terms, path-only searches and deep pages can be slower.
- [Page cache targets](https://sqlite.org/pragma.html#pragma_cache_size) are 2 MiB per reader, 4 MiB for updates and 8 MiB during builds. Memory mapping is off. Windows can cache disk pages independently. None of these settings caps total memory.
- The scanner skips inaccessible entries, invalid Unicode paths and link-like directory reparse points. One skip may represent an entire subtree. Scope excludes unmounted partitions and the app's own index directory. Search results are a snapshot of accessible entries.

## Measurements

One Windows x64 PC, two mounted NTFS fixed drives, Rust 1.101.0 release builds. The full scan ran during development. The secondary indexes were added separately to the same data before testing the release candidate. New builds create them automatically.

| Measurement | Observed |
| --- | ---: |
| Initial file and folder entries | 7,294,395 |
| Skips | 1,894 |
| Base scan time | 391.4 s |
| Sampled peak indexer working set | 27.6 MiB |
| Final database with secondary indexes | 2.28 GiB |
| Desktop working set at rest | 15.5 MiB |
| Desktop peak working set during final test | 32.3 MiB |
| Desktop input to result status, 16 queries | 60–77 ms |

The CLI benchmark times a first page, then 20 more runs per query with a new SQLite connection each time. Median warm times ranged from 0.58 to 8.91 ms across 16 queries. Median times included 4.00 ms for kernel32, 4.15 ms for report ext:pdf, 0.79 ms for type:code and 0.91 ms for sort:new. The desktop test used the same terms with alternating control queries, timed from setting the search box to seeing the updated result label. This includes the typing delay and excludes final screen painting. OS caches were not flushed. These results are specific to one machine and workload.

## Build

Install rustup with Windows MSVC and Visual Studio C++ Build Tools. The repository pins Rust 1.101.0 and bundles SQLite.

~~~powershell
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked --release
cargo build --locked --release
.\target\release\better-search.exe
~~~

Projects studied for interaction and indexing ideas include [FSearch](https://github.com/cboxdoerfer/fsearch), [fd](https://github.com/sharkdp/fd), [Lisdir](https://github.com/enricoottavoita/lisdir) and [Arama](https://github.com/mahmutka/arama).
