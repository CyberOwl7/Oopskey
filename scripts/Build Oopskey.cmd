@echo off
rem Makes a release build of Oopskey: target\dist\oopskey.exe.
call "%~dp0_build.cmd" build
exit /b %errorlevel%
