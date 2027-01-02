@echo off
rem Removes Oopskey from this PC and turns the spellcheck of Windows and other programs on again, if Oopskey
rem had turned it off. Your dictionary and settings stay.
call "%~dp0_build.cmd" uninstall
exit /b %errorlevel%
