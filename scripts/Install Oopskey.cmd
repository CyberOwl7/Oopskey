@echo off
rem Builds Oopskey, installs it for you on this PC and starts it. An older one is replaced, your settings stay.
call "%~dp0_build.cmd" install
exit /b %errorlevel%
