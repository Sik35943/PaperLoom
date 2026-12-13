$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$toolDir = Join-Path $PSScriptRoot '../.toolchain'
if (Test-Path (Join-Path $toolDir 'cargo/bin/cargo.exe')) {
    $env:RUSTUP_HOME = Join-Path $toolDir 'rustup'
    $env:CARGO_HOME = Join-Path $toolDir 'cargo'
    $env:Path = "$env:CARGO_HOME\bin;$env:Path"
}
if (!$env:CARGO_ENCODED_RUSTFLAGS -and !$env:RUSTFLAGS) {
    $flags = @("--remap-path-prefix=$root=.")
    $reg = if ($env:CARGO_HOME) { Join-Path $env:CARGO_HOME 'registry\src' } else { Join-Path $env:USERPROFILE '.cargo\registry\src' }
    if (Test-Path $reg) {
        $regPath = (Resolve-Path $reg).Path
        $flags += "--remap-path-prefix=$regPath=c"
        Get-ChildItem -LiteralPath $regPath -Directory -ErrorAction SilentlyContinue | ForEach-Object {
            $flags += "--remap-path-prefix=$($_.FullName)=c"
        }
    }
    $env:CARGO_ENCODED_RUSTFLAGS = ($flags -join [char]0x1f)
}
& cargo @args
exit $LASTEXITCODE
