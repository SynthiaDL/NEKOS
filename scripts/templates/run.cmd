@echo off
setlocal
"%~dp0bin\nekos.exe" --config "%~dp0runtime.toml" %*
exit /b %errorlevel%
