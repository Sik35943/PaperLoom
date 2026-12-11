$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent $MyInvocation.MyCommand.Path

$env:RUSTUP_HOME = Join-Path $Root ".toolchain\rustup"
$env:CARGO_HOME = Join-Path $Root ".toolchain\cargo"
$env:PATH = "$env:CARGO_HOME\bin;$env:PATH"

Write-Host "[1/2] Running frontend unit tests..." -ForegroundColor Cyan
Push-Location $Root
npm test

Write-Host "[2/2] Fast-compiling standalone paperloom.exe (embedded assets, skipping NSIS installer)..." -ForegroundColor Cyan
npx tauri build --no-bundle
Pop-Location

Write-Host "Done! Double-click run-local.bat to launch." -ForegroundColor Green
