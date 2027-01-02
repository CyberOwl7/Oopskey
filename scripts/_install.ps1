# Puts the finished build in the user's programs folder, the start menu and the list of installed apps,
# and starts it.
param([Parameter(Mandatory)][string]$Program)
$ErrorActionPreference = 'Stop'

$folder = Join-Path $env:LOCALAPPDATA 'Programs\Oopskey'
$installed = Join-Path $folder 'oopskey.exe'

# Copied under another name first, so that a full disk doesn't leave half a program.
New-Item -ItemType Directory -Force $folder | Out-Null
Copy-Item $Program "$installed.new" -Force
Copy-Item (Join-Path $PSScriptRoot '_uninstall.ps1') (Join-Path $folder 'uninstall.ps1') -Force

# Windows does not let a running program be replaced. Other people on this PC have their own.
$session = (Get-Process -Id $PID).SessionId
Get-Process oopskey -ErrorAction SilentlyContinue | Where-Object SessionId -eq $session | ForEach-Object {
    Write-Host 'Closing the Oopskey that is running...'
    Stop-Process -Id $_.Id -Force
    [void]$_.WaitForExit(10000)
}
Move-Item "$installed.new" $installed -Force

$shortcut = Join-Path ([Environment]::GetFolderPath('Programs')) 'Oopskey.lnk'
$link = (New-Object -ComObject WScript.Shell).CreateShortcut($shortcut)
$link.TargetPath = $installed
$link.WorkingDirectory = $folder
$link.Save()

# Lets Windows list it under Settings > Apps, and remove it there.
$entry = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Oopskey'
$shell = Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe'
$uninstall = "`"$shell`" -NoProfile -ExecutionPolicy Bypass -File `"$folder\uninstall.ps1`""
New-Item $entry -Force | Out-Null
@{
    DisplayName     = 'Oopskey'
    DisplayIcon     = $installed
    DisplayVersion  = (Get-Item $installed).VersionInfo.ProductVersion
    Publisher       = 'CyberOwl7'
    InstallLocation = $folder
    UninstallString = "$uninstall -Wait"
}.GetEnumerator() | ForEach-Object { Set-ItemProperty $entry $_.Key $_.Value }
Set-ItemProperty $entry EstimatedSize ([int]((Get-Item $installed).Length / 1KB)) -Type DWord
Set-ItemProperty $entry NoModify 1 -Type DWord
Set-ItemProperty $entry NoRepair 1 -Type DWord

# Started by Explorer, it doesn't belong to the program that runs this script and outlives it.
explorer.exe $installed
$running = $null
for ($try = 0; $try -lt 40 -and -not $running; $try++) {
    Start-Sleep -Milliseconds 500
    $running = Get-Process oopskey -ErrorAction SilentlyContinue | Where-Object SessionId -eq $session
}
if (-not $running) {
    Write-Host "X Oopskey is installed, but did not start. Start it yourself: $installed"
    exit 1
}
Write-Host 'Oopskey is running. Its icon is in the tray, next to the clock (maybe behind the ^ arrow).'
Write-Host "Done: $installed"
exit 0
