<div align="center">

[![Better Search 2.0 for Windows](docs/assets/wordmark.svg)](https://fahadarfin.github.io/Better-Search-2.0/)

**Find files, preview documents and explore disk usage in a native Rust app.**

[**Download for Windows x64 ↓**](https://github.com/FahadArfin/Better-Search-2.0/releases/download/v0.4.20/better-search.exe)　·　[Website](https://fahadarfin.github.io/Better-Search-2.0/)　·　[CLI & checksums](https://github.com/FahadArfin/Better-Search-2.0/releases/tag/v0.4.20)　·　[User guide](GUIDE.md)

Portable, unsigned preview **v0.4.20**  ·  [MIT license](LICENSE)  ·  [Privacy policy](PRIVACY.md)  ·  [Code signing policy](CODE_SIGNING.md)

</div>

[![Better Search showing Atlas files and a first-page PDF preview](docs/assets/search.png)](docs/assets/search.png)

Search by filename, narrow results by size or date, and press **F3** to check a document, image or video before opening it. Better Search reads results in batches of 200 and keeps up to three batches in the list. The full index lives in a local SQLite database.

## Memory compared with Everything

On December 28, 2026, Better Search indexed **7.43 million entries** on a Windows 11 PC. Its median working set was **41.5 MiB** compared with **838.5 MiB** for Everything on the same machine. We sampled both running desktops and the Everything service once per second for 60 readings.

| Process | Median working set | Median private bytes |
| :--- | ---: | ---: |
| **Better Search 0.4.15** | **41.5 MiB** | **15.8 MiB** |
| Everything 1.4.1.1022 | 838.5 MiB | 872.7 MiB |
| Everything service, reported separately | 4.5 MiB | 4.0 MiB |

Working set measures resident memory. Private bytes measure private committed memory. Better Search was displaying System and Everything was in the background. The two sessions had different uptimes and potentially different index coverage. Windows can also cache data outside these processes. Your results will vary.

[Interactive chart](https://fahadarfin.github.io/Better-Search-2.0/#memory) · [Method and ranges](docs/benchmarks/README.md) · [Raw samples](docs/benchmarks/samples.csv) · [Run the sampler](docs/benchmarks/measure.ps1) · [Earlier search timings](GUIDE.md#earlier-search-and-indexing-measurements)

<details>
<summary><b>Search speed compared with Everything</b> · 480 timed commands</summary>


We timed **480 commands** on one Windows 11 PC. Both apps searched C: and E: for the same 12 filename fragments, returning up to 200 paths per command. Each cell shows **median / p95** elapsed time over 120 warm runs. Lower is faster.

| Order | Better Search 0.4.17 | Everything 1.4.1.1022 via ES |
| --- | ---: | ---: |
| Name A–Z | **13.51 / 131.62 ms** | 451.22 / 609.79 ms |
| Each app’s default | **9.86 / 13.80 ms** | 455.86 / 591.37 ms |

With name sorting, Better Search had the lower median for 11 of 12 queries. Everything won on `config` at **70.52 ms** versus **123.76 ms**. These are end-to-end CLI timings including process startup, output and communication with the running Everything app. They do not measure desktop typing latency or isolate either search engine.

The indexes differed in coverage and freshness (7.43M vs 7.58M entries). Everything returned one more path each for `explorer.exe` and `notepad.exe`. Default order can also select different first pages.

[Interactive results](https://fahadarfin.github.io/Better-Search-2.0/#speed) · [All queries and methodology](docs/benchmarks/search.md) · [Raw timings](docs/benchmarks/search.csv) · [Reproduce the test](docs/benchmarks/search.py)

</details>

## Explore the desktop

| Storage | System |
| :--- | :--- |
| [![Disk usage split between a ring chart and folder tree](docs/assets/storage.png)](docs/assets/storage.png) | [![Microsoft Edge processes grouped by app and sorted by RAM](docs/assets/system.png)](docs/assets/system.png) |
| Follow a large folder through rings, bars or a treemap. Expand the tree to see what’s inside. | Sort apps by CPU, RAM, GPU or VRAM. Expand a group to inspect its individual processes. |

Screenshots show v0.4.17 with a sample project and a filtered live process view. Click any screenshot for full size.

## Get started

1. Run **better-search.exe** as a normal user. Choose **Refresh**, review the drives, then build your index.
2. Type a filename or try a query below. The result list stays empty until you search.
3. Press **F3** for a preview, **Ctrl+Enter** to reveal a file in Explorer, or **Ctrl+Alt+Space** for the launcher while the app is running.

| Try this | Find |
| --- | --- |
| `report ext:pdf,docx` | Reports in either format |
| `drive:E type:video min:1gb` | Large videos on E |
| `path:downloads days:7 sort:new` | Recent downloads, newest first |
| `~workspcae` | Names within one typo of the query |

**Local storage** · The index contains unencrypted names, paths and metadata under `%LOCALAPPDATA%\BetterSearch`. Rebuilds need temporary disk space. Drives without readable NTFS journals need manual refreshes.

**SSD-friendly mode** is on by default. Automatic updates slow down after heavy writes. The app targets 420 MB of process writes per day, with no guaranteed cap. A busy session can delay results by up to an hour between checks. Use **Refresh** to catch up now or **Settings → Read / write activity** to see session counters and frequently changed folders. [How background updates work](GUIDE.md#background-io)

**Code signing policy** · We applied to the SignPath Foundation for free signing. Current previews are unsigned. [Review the signing process](CODE_SIGNING.md) before downloading.

**Updates** · Use **Update** in the sidebar to check GitHub. Download the optional CLI separately.

[Controls and preview formats](GUIDE.md#controls) · [NTFS indexing](GUIDE.md#one-live-ntfs-index) · [CLI examples](GUIDE.md#optional-cli) · [Build from source](GUIDE.md#build-on-windows) · [Report an issue](https://github.com/FahadArfin/Better-Search-2.0/issues)
