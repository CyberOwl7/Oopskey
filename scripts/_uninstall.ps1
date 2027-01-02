# Removes Oopskey and puts back what it changed in Windows and in other programs. The dictionary and the
# settings stay. -Wait keeps the window open at the end, so that the result can be read.
param([switch]$Wait)
$ErrorActionPreference = 'Stop'

function Finish([int]$Code) {
    if ($Wait) { Read-Host 'Press Enter to close' | Out-Null }
    exit $Code
}

$folder = Join-Path $env:LOCALAPPDATA 'Programs\Oopskey'
$installed = Join-Path $folder 'oopskey.exe'
try {
    # Windows doesn't delete a folder that somebody is in.
    Set-Location $env:SystemRoot
    if (Test-Path $installed) {
        Write-Host 'Closing Oopskey and putting back the spellcheck of Windows and other programs...'
        # PowerShell only waits for a program with windows if it is told to.
        $names = [IO.Path]::GetTempFileName()
        $run = Start-Process $installed '--uninstall' -Wait -PassThru -RedirectStandardOutput $names
        $open = @(Get-Content $names -Encoding UTF8)
        Remove-Item $names
        if ($run.ExitCode -eq 2) {
            Write-Host 'X These programs are still open, maybe in the tray. Oopskey turned their own spellcheck'
            Write-Host "  off and can only turn it on again while they are closed: $($open -join ', ')"
            Write-Host '  Quit them, then run this again. Nothing was deleted yet.'
            Finish 1
        }
        if ($run.ExitCode -ne 0) {
            Write-Host 'X Oopskey did not quit. Quit it from its icon in the tray, then run this again.'
            Finish 1
        }
    }
    # Only what the installer put there.
    foreach ($file in 'oopskey.exe', 'oopskey.exe.new', 'uninstall.ps1') {
        $path = Join-Path $folder $file
        if (Test-Path $path) { Remove-Item $path -Force }
    }
    if ((Test-Path $folder) -and -not (Get-ChildItem $folder -Force)) { Remove-Item $folder }
    $shortcut = Join-Path ([Environment]::GetFolderPath('Programs')) 'Oopskey.lnk'
    if (Test-Path $shortcut) { Remove-Item $shortcut }
    $entry = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Oopskey'
    if (Test-Path $entry) { Remove-Item $entry }
} catch {
    Write-Host "X $_"
    Finish 1
}
Write-Host 'Oopskey is removed.'
Write-Host "Your dictionary and settings are still in $env:APPDATA\Oopskey. Delete that folder if you don't need them."
Finish 0
