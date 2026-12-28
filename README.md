# Better Search 2.0

A native Windows file finder written in Rust. Search a disk-backed index, monitor NTFS changes and inspect results without keeping millions of names in the application heap.

[Download for Windows x64](https://github.com/FahadArfin/Better-Search-2.0/releases/download/v0.3.0/better-search.exe) · [Release, CLI and checksums](https://github.com/FahadArfin/Better-Search-2.0/releases/tag/v0.3.0)

![Graphite desktop with a sample directory](preview.png)

## First run

Launch **better-search.exe** as a normal user. The portable preview is unsigned. Select **Index drives** to review the drive letters and build the live index. Existing v0.2 indexes work without conversion. A rebuild uses temporary disk space and keeps the previous snapshot available until replacement.

The app polls supported NTFS journals about every five seconds while open and replays available records at startup. Rebuild after a journal gap or changes to exclusions. Drives without readable journals require a manual refresh. Selection, scrolling, sorting and later pages can defer visible refresh. Repeat a query to refresh the view.

## Controls

| Action | Control |
| --- | --- |
| Switch between the main window and an always-on-top launcher | Ctrl+Alt+Space while running, or Compact |
| Focus search / clear input | Ctrl+F / Esc |
| Select a result / reveal in Explorer | Down / Enter or double-click |
| Copy a selected path | Ctrl+C |
| Preview the selected file | F3 |
| Save or remove a query | Ctrl+D |
| Pin or unpin a path | Ctrl+B |
| Open saved searches or favorites | Sidebar |
| Change palette, cache, exclusions or compression | Tools / config |

The launcher needs an available system hotkey. Choose Graphite, Light or Terminal. Previews display up to 8 KiB as UTF-8 text or hexadecimal data. They do not render document formats or execute files. **Duplicates** compares a selected nonempty file byte for byte against local same-size candidates across the live index in 32 KiB chunks. Comparison is opt-in, skips unavailable files and does not delete anything. Results reflect the state of files during comparison. Changing files or incomplete coverage can affect matches.

## Search examples

| Query | Results |
| --- | --- |
| report ext:pdf,docx | Reports in either format |
| drive:E type:video min:1gb | Large videos |
| path:downloads days:7 sort:new | Recently modified downloads |
| type:folder project | Folder names containing project |
| type:code sort:size | Source files, largest first |
| ~workspcae | Substrings within one typo of workspcae |
| mft:kernel32.dll | Literal lookup in the optional MFT snapshot |

Regular filters are separated by spaces. Other options include max:500kb and sort:name. Size units use powers of 1024. Categories include file, folder, image, document, audio, video, archive and code. Fuzzy search accepts 3–255 characters and allows one substitution, insertion, deletion or adjacent transposition. Six or more characters use trigram candidates. Shorter fuzzy terms may scan the entire database.

## Optional MFT snapshot

**Tools / config → Rebuild MFT snapshot (UAC)** runs a separate elevated process. Windows requires elevated volume access for [FSCTL_ENUM_USN_DATA](https://learn.microsoft.com/en-us/windows/win32/api/winioctl/ni-winioctl-fsctl_enum_usn_data). Use only with fixed NTFS drives you administer. The job reads file references and names and writes a local snapshot. The regular desktop stays unelevated.

**Privacy:** The snapshot can expose protected filenames to the user who owns the database. It uses volume-wide enumeration and refuses to build with exclusions configured. Adding an exclusion later does not purge an existing snapshot. Delete mft.sqlite to remove it. The mft: prefix searches this independent snapshot by name only. Live updates, date, size, sorting and category filters belong to the normal index. Hard links, permissions, filesystem changes and record coverage can produce different counts. Rebuild the snapshot to refresh it.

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

Each index command replaces the live index. Use non-overlapping roots. The exclude command toggles an absolute directory and requires rebuilding for full effect. Close the desktop before changing compression with the CLI. The GUI compression preference applies at the next rebuild. In an elevated terminal, **bs.exe mft C:\ E:\** creates a snapshot for those drives.

## Storage and memory

- Both executables use %LOCALAPPDATA%\BetterSearch. Names, paths, metadata, favorites and saved queries are stored locally without encryption. Close both programs before clearing index-v2.sqlite or mft.sqlite. Version 0.1 used files.sqlite.
- [Batched directory metadata](https://learn.microsoft.com/en-us/windows/win32/api/winbase/ns-winbase-file_id_both_dir_info) lets the normal scanner store parent paths once. It skips inaccessible entries, invalid Unicode names, link-like reparse subtrees and its own database folder. A skipped directory can represent many files.
- [SQLite FTS5](https://sqlite.org/fts5.html#the_trigram_tokenizer) accelerates literal substring queries from three characters. Shorter literal terms scan names with ASCII case folding. Path-only queries, compound sorts and deep pages can be slower.
- The [SQLite cache target](https://sqlite.org/pragma.html#pragma_cache_size) defaults to 1 MiB per reader. Live updates use twice the setting and builds use four times it. GUI options range from 1–8 MiB and the CLI accepts 1–32 MiB. Windows file caching, large changed directories, temporary buffers and native controls are additional memory. These settings do not cap total process RAM.
- NTFS compression is attempted by default for regular rebuilds. Unsupported volumes retain an uncompressed database. A page holds 200 results. No service continues after exit.

## Measurements on one Windows PC

Rust 1.101.0 release builds, two mounted NTFS fixed drives. Both scans overlapped during development. The optional snapshot and the live index are separate.

| Measurement | Observed |
| --- | ---: |
| Regular scan / skips | 7,295,028 entries / 1,894 skips |
| Scan including sort indexes and compression | 406.9 s |
| Sampled peak indexer working set | 22.3 MiB |
| Initial compressed allocation / logical size | 937 MiB / 2.28 GiB |
| Optional MFT snapshot | 7,219,627 records, about 116 s, 1.31 GiB |
| Desktop working set after startup sync | 16.1 MiB |
| Highest desktop peak across two search runs | 33.5 MiB |
| CLI warm median range across 16 queries | 0.91–9.30 ms |
| Desktop input to updated status across two 19-query runs | 60–371 ms |

The CLI benchmark opens a fresh SQLite connection per query, records a first page and then measures 20 repetitions. Windows caches were not flushed. The desktop test included the typing delay and alternated control queries with normal, fuzzy and MFT searches. It measured the result label update, excluding final screen painting. Most timings fell below 100 ms. A 371 ms outlier occurred during a run with live updates. Separate tests found a cross-drive duplicate and observed new files, rename and deletion in about 5–7 seconds. These are observations on one workload.

## Build on Windows

Install rustup with MSVC and Visual Studio C++ Build Tools. Rust 1.101.0 is pinned and SQLite is bundled.

~~~powershell
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked --release
cargo build --locked --release
.\target\release\better-search.exe
~~~

Projects studied for interaction and indexing ideas include [FSearch](https://github.com/cboxdoerfer/fsearch), [fd](https://github.com/sharkdp/fd), [Lisdir](https://github.com/enricoottavoita/lisdir) and [Arama](https://github.com/mahmutka/arama).
