# Fails if the program names any Windows networking library.
param([Parameter(Mandatory)][string]$Program)

$bytes = [IO.File]::ReadAllBytes((Resolve-Path $Program))
$text = [Text.Encoding]::ASCII.GetString($bytes)
$libraries = 'ws2_32', 'wsock32', 'mswsock', 'winhttp', 'wininet', 'urlmon', 'webio', 'dnsapi'
$found = $libraries | Where-Object { $text -match "(?i)$_\.dll" }
if ($found) {
    Write-Error "$Program uses networking libraries: $($found -join ', ')"
    exit 1
}
Write-Host "$Program uses no networking library."
