# Puts the finished build in the user's programs folder and the start menu, and starts it.
param([Parameter(Mandatory)][string]$Program)
$ErrorActionPreference = 'Stop'

$folder = Join-Path $env:LOCALAPPDATA 'Programs\Oopskey'
$installed = Join-Path $folder 'oopskey.exe'

# Windows does not let a running program be replaced.
Get-Process oopskey -ErrorAction SilentlyContinue | ForEach-Object {
    Write-Host 'Closing the Oopskey that is running...'
    Stop-Process -Id $_.Id -Force
    [void]$_.WaitForExit(10000)
}

New-Item -ItemType Directory -Force $folder | Out-Null
Copy-Item $Program $installed -Force

$shortcut = Join-Path ([Environment]::GetFolderPath('Programs')) 'Oopskey.lnk'
$link = (New-Object -ComObject WScript.Shell).CreateShortcut($shortcut)
$link.TargetPath = $installed
$link.WorkingDirectory = $folder
$link.Save()

# Started by Explorer, it doesn't belong to the program that runs this script and outlives it.
explorer.exe $installed
$running = $null
for ($try = 0; $try -lt 40 -and -not $running; $try++) {
    Start-Sleep -Milliseconds 500
    $running = Get-Process oopskey -ErrorAction SilentlyContinue
}
if (-not $running) {
    Write-Host "X Oopskey is installed, but did not start. Start it yourself: $installed"
    exit 1
}
Write-Host 'Oopskey is running. Its icon is in the tray, next to the clock (maybe behind the ^ arrow).'
Write-Host "Done: $installed"
exit 0
