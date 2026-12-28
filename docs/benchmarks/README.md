# Windows memory measurements

On December 28, 2026, we sampled three processes on one Windows 11 Pro machine (build 26300, 31.6 GiB usable RAM). Each row contains one reading per process in bytes. We scheduled 60 readings one second apart using a monotonic clock. The first and last readings were 59.006 seconds apart.

| Process | Working set, median | Working set, min–max | Private bytes, median |
| --- | ---: | ---: | ---: |
| Better Search 0.4.15 desktop | 41.5 MiB | 36.23–49.05 MiB | 15.8 MiB |
| Everything 1.4.1.1022 desktop | 838.5 MiB | 838.50–838.53 MiB | 872.7 MiB |
| Everything service | 4.5 MiB | 4.38–4.47 MiB | 4.0 MiB |

The [working set](https://learn.microsoft.com/en-us/dotnet/api/system.diagnostics.process.workingset64) counts resident pages and can include shared pages. [Private bytes](https://learn.microsoft.com/en-us/dotnet/api/system.diagnostics.process.privatememorysize64) measure private committed memory, some of which can be paged out. Keep these columns separate. Adding process working sets can double-count shared pages.

## What was running

- Better Search was on the System view after about 19 minutes of uptime. Its live index reported 7,431,560 entries on C and E just before sampling. The SQLite file was 2.57 GiB by logical length. The website screenshots use a separate copy of v0.4.17.
- Everything had been running for about 10 hours without a visible main window. Its NTFS configuration included C, D and E. Only C and E were mounted as fixed drive letters. Everything's exact indexed count and exclusions were not verified.
- The sampler left both sessions running as found. It issued no searches, cache resets or rebuilds. Different session histories, index coverage, settings and background activity limit comparisons. This is a snapshot of desktop use. It cannot establish peak memory, total system RAM savings, SSD traffic or relative query speed. Windows may cache database pages outside the measured processes.

## Run it yourself

With one desktop of each app and the Everything service running, use PowerShell in this directory. Record versions, indexed roots and app state separately. The script reads process counters and emits CSV without paths, queries or process IDs.

~~~powershell
.\measure.ps1 | Set-Content -Encoding ascii local.csv
$rows = Import-Csv local.csv
foreach ($key in $rows[0].PSObject.Properties.Name | Select-Object -Skip 1) {
    $values = @($rows | ForEach-Object { [double]$_.$key } | Sort-Object)
    $median = ($values[29] + $values[30]) / 2
    "{0}  {1:N1} MiB" -f $key, ($median / 1MB)
}
~~~

[Original samples](samples.csv) · [PowerShell sampler](measure.ps1)
