param(
    [Parameter(Mandatory)][string]$Directory,
    [Parameter(Mandatory)][string]$Version,
    [ValidateSet('unsigned-preview', 'signpath')][string]$Mode = 'unsigned-preview',
    [string]$Publisher
)
$ErrorActionPreference = 'Stop'
foreach ($name in 'better-search.exe', 'bs.exe') {
    $file = Get-Item -LiteralPath (Join-Path $Directory $name)
    $info = $file.VersionInfo
    if ($info.OriginalFilename -cne $name -or $info.ProductName -cne 'Better Search 2.0' -or
        $info.ProductVersion -cne $Version -or $info.FileVersion -cne $Version) {
        throw "Unexpected product metadata for $name"
    }
    $signature = Get-AuthenticodeSignature -LiteralPath $file.FullName
    if ($Mode -eq 'signpath') {
        if (!$Publisher -or $signature.Status -ne 'Valid' -or
            $signature.SignerCertificate.Subject -cne $Publisher -or !$signature.TimeStamperCertificate) {
            throw "Missing or unexpected timestamped signature for $name"
        }
    } elseif ($signature.Status -ne 'NotSigned') {
        throw "Expected an unsigned build of $name"
    }
    "$((Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash.ToLowerInvariant())  $name"
}
