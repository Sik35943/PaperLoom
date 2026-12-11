@echo off
set "PAPERLOOM_DATA_DIR=%~dp0PaperLoomData"
start "" "%~dp0src-tauri\target\release\paperloom.exe"
