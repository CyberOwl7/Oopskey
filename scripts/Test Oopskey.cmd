@echo off
rem Runs the tests of the checker. The ones that type into real windows run on GitHub.
call "%~dp0_build.cmd" test
exit /b %errorlevel%
