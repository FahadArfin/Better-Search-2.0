# First-page search latency on Windows

December 28, 2026 · Windows 11 Pro build 26300 · Ryzen 7 9800X3D · 31.6 GiB usable RAM · C: and E: on NTFS

We compared [Better Search 0.4.17](https://github.com/FahadArfin/Better-Search-2.0/releases/tag/v0.4.17) with Everything 1.4.1.1022 via the [official ES command-line client](https://www.voidtools.com/support/everything/command_line_interface/) 1.1.1.40 x64. The CLI uses the release search implementation. The earlier [memory snapshot](README.md) used a different Better Search version.

## Median elapsed time in milliseconds

Each query ran ten times per app in each mode. **BS** means Better Search and **ES** means Everything via ES. A slash in Rows separates BS and ES counts. All counts stayed constant across trials.

| Filename fragment | BS A–Z | ES A–Z | BS default | ES default | Rows |
| --- | ---: | ---: | ---: | ---: | ---: |
| `js` | 10.33 | 74.82 | 9.54 | 72.34 | 200 |
| `config` | 123.76 | 70.52 | 9.35 | 70.75 | 200 |
| `readme` | 78.50 | 578.35 | 9.88 | 565.82 | 200 |
| `project` | 77.58 | 87.10 | 9.95 | 85.09 | 200 |
| `setup` | 39.96 | 76.14 | 9.74 | 76.49 | 200 |
| `.pdf` | 13.55 | 229.29 | 9.12 | 230.40 | 200 |
| `.mp4` | 11.91 | 460.30 | 9.26 | 474.64 | 200 |
| `package.json` | 119.83 | 434.63 | 9.61 | 429.08 | 200 |
| `kernel32.dll` | 10.67 | 552.62 | 10.63 | 521.52 | 12 |
| `explorer.exe` | 11.81 | 528.75 | 11.42 | 553.66 | 27 / 28 |
| `notepad.exe` | 10.27 | 565.64 | 10.05 | 545.12 | 13 / 14 |
| `bsnomatch9f31x` | 8.59 | 524.84 | 8.63 | 536.43 | 0 |
| **Pooled median** | **13.51** | **451.22** | **9.86** | **455.86** | |
| **Pooled p95** | **131.62** | **609.79** | **13.80** | **591.37** | |

## What these numbers mean

- The timer starts before launching each CLI and stops after exit with stdout and stderr captured in memory. This includes Windows startup overhead for each command, opening the SQLite reader for BS, IPC to the already running Everything process for ES, and printing results. No GUI, typing delay, rendering, indexing or cold-cache figures are measured. Avoid projecting the ratios onto interactive search.
- Both tools searched existing indexes on the same two drives. BS reported 7,431,560 entries and 80 skips. ES reported 7,575,955 before the run and 7,576,028 afterward. The test checked drive scope before and after, without rebuilding or freezing the indexes. Coverage, update timing and exclusions may differ.
- Terms are case-insensitive filename substrings, including the dots. Each command prints up to 200 paths. The sampler checks each returned drive and filename. Equal counts at the cap do not establish equal matches. A separate path comparison found all 12 kernel32.dll paths in common and one additional ES path each for explorer.exe and notepad.exe.
- Name A–Z requests a name sort from each app. Collation, folder placement and tie handling can differ. Default mode leaves each tool free to choose its own order. [Better Search](../../src/query.rs) can stop after filling a page plus one lookahead row in default mode. Sorting broad matches can cost much more.
- One unmeasured pass warmed each query and mode. We shuffled query/mode pairs each round and alternated which app ran first for each query. Ten measured rounds produced 240 pairs. Each pooled column covers 120 individual timings. The median averages the two middle values and p95 uses nearest rank. This single-machine workload gives each term equal weight.

## Reproduce

Use Python 3 on Windows with both drives already indexed and Everything running. Run from this directory with paths to the two CLIs. The first command creates a new CSV. The second summarizes the published data offline. The summary prints median / p95 and distinct row counts for BS followed by ES.

~~~powershell
python search.py C:\tools\bs.exe C:\tools\es.exe local.csv
python search.py search.csv
~~~

The [sampler](search.py) runs `bs find TERM` and `es -n 200 TERM`, then requests alphabetical order with `bs find "TERM sort:name"` and `es -n 200 -sort name TERM`. The [CSV](search.csv) records nanoseconds, order and counts without file paths.

| Executable | SHA-256 |
| --- | --- |
| bs.exe | `5d7f6dce087369275126c1403fcc9e709106b97944413cb2933791da0278ed01` |
| es.exe | `7fadef668b9d1740c58f7e8935e559d7ac89265923969228ab868791b8005731` |
