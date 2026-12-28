# Better Search 2.0

A small native Windows filename search app written in Rust. It stores a searchable snapshot on disk and loads one page of matches at a time.

[Download the Windows x64 preview](https://github.com/FahadArfin/Better-Search-2.0/releases/tag/v0.1.0)

## Start searching

1. Download and run **better-search.exe**. The preview is portable and unsigned. Run it as your normal Windows user.
2. Choose **Index fixed drives** and review the drive letters. This replaces the previous snapshot. Allow time and free disk space for a full directory walk and a second copy of the index during rebuilds.
3. Type part of a file or folder name, such as zlib or .pdf. Double-click a result to select it in Explorer. Use Previous and Next to move through pages of 200 results.
4. Rebuild after changes. The app does not monitor the filesystem yet. The previous snapshot remains available while a replacement is built.

For selected folders, download the optional **bs.exe** and run these commands in PowerShell. Each index command replaces the entire snapshot. Use non-overlapping roots.

~~~powershell
.\bs.exe index "$HOME\Documents" "$HOME\Downloads"
.\bs.exe status
.\bs.exe find "project report"
~~~

Both tools share the unencrypted file at %LOCALAPPDATA%\BetterSearch\files.sqlite. Its speed depends on the drive hosting Local AppData. Names and full paths stay on this computer. Close the tools and delete that file to clear the index.

## Design and limits

- [SQLite FTS5 trigrams](https://sqlite.org/fts5.html#the_trigram_tokenizer) accelerate literal substring matches of three or more characters. Shorter terms scan names with ASCII case folding and can be much slower. Results follow index order. Searches cover names only, without file contents or path filters.
- [SQLite cache targets](https://sqlite.org/pragma.html#pragma_cache_size) are 2 MiB per reader and 4 MiB for the builder. Memory mapping is off. Windows can still cache disk pages in reclaimable memory. These settings do not cap total RAM.
- The scanner uses normal directory access. It skips inaccessible entries, invalid Unicode paths and reparse directory subtrees, including some cloud folders. A skipped directory can represent many files. A scan is not a point-in-time filesystem snapshot.
- No background service runs after exit. A forced termination may leave a temporary build file in the index directory.

## Local measurements

An initial Rust 1.98.1 Windows x64 release build walked the Windows directory and a Rust package source cache. It indexed 424,122 entries with 51 skips in 110 seconds. The database occupied 137 MiB. The CLI indexer reached a sampled peak working set of 13.7 MiB.

With this snapshot, a hidden desktop smoke test exercised search, next/previous pages and zero results. The app reported 1.4–3.0 ms per query for those cases, excluding the 120 ms typing delay and rendering. Peak working set was 15.3 MiB. These are warm local observations on a subset of one PC. Cold starts, short searches and multi-million-entry drives need separate testing.

## Build on Windows

Install rustup for Windows MSVC (this project pins Rust 1.101.0) and Visual Studio C++ Build Tools. SQLite is bundled.

~~~powershell
cargo test --locked --release
cargo build --locked --release
.\target\release\better-search.exe
~~~

