# Run alongside one Better Search desktop and one Everything desktop.
$ErrorActionPreference = "Stop"
$service = Get-CimInstance Win32_Service -Filter "Name='Everything' AND State='Running'"
$better = @(Get-Process better-search)
$everything = @(Get-Process Everything | Where-Object Id -ne $service.ProcessId)
if (!$service -or $better.Count -ne 1 -or $everything.Count -ne 1) {
    throw "Expected one desktop of each app and the Everything service"
}
$processes = [ordered]@{
    BetterSearch = $better[0]
    Everything = $everything[0]
    Service = Get-Process -Id $service.ProcessId
}
$clock = [Diagnostics.Stopwatch]::StartNew()
$rows = foreach ($second in 0..59) {
    $delay = 1000 * $second - $clock.ElapsedMilliseconds
    if ($delay -gt 0) { Start-Sleep -Milliseconds $delay }
    $row = [ordered]@{ElapsedMs = $clock.ElapsedMilliseconds}
    foreach ($name in $processes.Keys) {
        $p = $processes[$name]
        $p.Refresh()
        if ($p.WorkingSet64 -le 0 -or $p.PrivateMemorySize64 -le 0) { throw "Missing counters for $name" }
        $row["${name}WorkingSet"] = $p.WorkingSet64
        $row["${name}PrivateBytes"] = $p.PrivateMemorySize64
    }
    [pscustomobject]$row
}
$rows | ConvertTo-Csv -NoTypeInformation
