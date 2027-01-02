@echo off
rem Shared by the scripts in this folder: gets Flickwort's part of the code, checks for Rust, then runs "build",
rem "test" or "install". "uninstall" needs none of that.
setlocal
cd /d "%~dp0.."

if /i "%~1"=="uninstall" (
  powershell -NoProfile -ExecutionPolicy Bypass -File scripts\_uninstall.ps1
  if errorlevel 1 goto failed
  goto passed
)

rem Only the first time, and when Oopskey moved on to a newer Flickwort, this needs the internet.
echo Getting the language data from Flickwort...
git submodule update --init vendor/flickwort
if errorlevel 1 (
  echo X Could not get Flickwort. Git's message above says why.
  goto failed
)

rem Started from Explorer, a freshly installed Rust may not be on PATH yet.
where cargo >nul 2>nul
if errorlevel 1 if exist "%USERPROFILE%\.cargo\bin\cargo.exe" set "PATH=%USERPROFILE%\.cargo\bin;%PATH%"
where cargo >nul 2>nul
if errorlevel 1 (
  echo X Rust is missing. Get it from https://rustup.rs, then run this again.
  goto failed
)

if /i "%~1"=="test" (
  cargo test --release --locked --target-dir target -p oopskey-core
  if errorlevel 1 goto failed
  goto passed
)

echo Building Oopskey. The first time takes several minutes.
cargo build --profile dist --locked --target-dir target -p oopskey
if errorlevel 1 (
  echo.
  echo X The build failed. If the message above is about link.exe or rc.exe, get the Visual Studio Build Tools
  echo   from https://visualstudio.microsoft.com/visual-cpp-build-tools/ with "Desktop development with C++".
  echo   If it is about the version of Rust, run: rustup update
  goto failed
)
if /i not "%~1"=="install" (
  echo Done: target\dist\oopskey.exe
  goto passed
)
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\_check-offline.ps1 target\dist\oopskey.exe
if errorlevel 1 goto failed
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\_install.ps1 target\dist\oopskey.exe
if errorlevel 1 goto failed

:passed
set "RC=0"
goto done
:failed
set "RC=1"
:done
rem Keep the window of a double-clicked script open, so that the result can be read.
if defined CI goto end
if defined REPODECK_NO_PAUSE goto end
setlocal enabledelayedexpansion
set "LINE=!CMDCMDLINE!"
if /i not "!LINE: /c =!"=="!LINE!" (
  echo.
  pause
)
:end
exit /b %RC%
