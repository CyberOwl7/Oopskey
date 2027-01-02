# Fails if the program names any Windows networking library.
param([Parameter(Mandatory)][string]$Program)
$ErrorActionPreference = 'Stop'

$bytes = [IO.File]::ReadAllBytes((Resolve-Path $Program))
$text = [Text.Encoding]::ASCII.GetString($bytes)
$libraries = 'ws2_32', 'wsock32', 'mswsock', 'winhttp', 'wininet', 'urlmon', 'webio', 'dnsapi',
    'httpapi', 'websocket', 'winhttpcom', 'rasapi32'
$found = $libraries | Where-Object { $text -match "(?i)$_\.dll" }
if ($found) {
    Write-Host "X $Program uses networking libraries: $($found -join ', ')"
    exit 1
}
Write-Host "$Program uses no networking library."
