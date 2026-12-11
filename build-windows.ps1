$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent $MyInvocation.MyCommand.Path

$env:RUSTUP_HOME = Join-Path $Root ".toolchain\rustup"
$env:CARGO_HOME = Join-Path $Root ".toolchain\cargo"
$env:PATH = "$env:CARGO_HOME\bin;$env:PATH"

Write-Host "[1/4] Building & verifying frozen Python Sidecar + offline assets..." -ForegroundColor Cyan
Push-Location (Join-Path $Root "sidecar-py")
& ".\.venv\Scripts\python.exe" build_sidecar.py
& ".\.venv\Scripts\python.exe" verify_build.py
Pop-Location

Write-Host "[2/4] Running frontend unit tests..." -ForegroundColor Cyan
Push-Location $Root
npm test

Write-Host "[3/4] Running Rust backend tests..." -ForegroundColor Cyan
cargo test --manifest-path (Join-Path $Root "src-tauri\Cargo.toml")

Write-Host "[4/4] Building Windows x64 offline NSIS installer..." -ForegroundColor Cyan
npm run tauri build
Pop-Location

Write-Host "Build completed! Installer located at:" -ForegroundColor Green
Write-Host (Join-Path $Root "src-tauri\target\release\bundle\nsis\PaperLoom_1.0.0_x64-setup.exe") -ForegroundColor Green
