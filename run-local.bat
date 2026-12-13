@echo off
setlocal
set "PAPERLOOM_DATA_DIR=%~dp0PaperLoomData"
if not exist "%~dp0target\release\paperloom.exe" (
    echo Run build-local-fast.ps1 first.
    exit /b 1
)
start "" "%~dp0target\release\paperloom.exe"
