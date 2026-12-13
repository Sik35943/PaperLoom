$ErrorActionPreference = 'Stop'
Push-Location $PSScriptRoot
try {
    & ./tools/cargo.ps1 test --locked --workspace
    if ($LASTEXITCODE) { throw 'Rust tests failed' }
    & ./tools/cargo.ps1 build --locked --release --bin paperloom
    if ($LASTEXITCODE) { throw 'Native build failed' }
    Get-Item -LiteralPath 'target/release/paperloom.exe' | Select-Object FullName,Length
} finally {
    Pop-Location
}
