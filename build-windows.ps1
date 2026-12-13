param([switch]$SkipBuild)
$ErrorActionPreference = 'Stop'
Push-Location $PSScriptRoot
try {
    if (!$SkipBuild) { & ./build-local-fast.ps1 }
    $compiler = Get-Command 'makensis.exe' -ErrorAction SilentlyContinue | Select-Object -First 1 -ExpandProperty Source
    if (!$compiler) {
        $compiler = Get-Item -LiteralPath '.toolchain/nsis/makensis.exe',"${env:ProgramFiles(x86)}/NSIS/makensis.exe","$env:ProgramFiles/NSIS/makensis.exe" -ErrorAction SilentlyContinue |
            Select-Object -First 1 -ExpandProperty FullName
    }
    if (!$compiler) { throw 'Install NSIS to create the installer. Portable executable is in target/release.' }
    & $compiler /V2 'tools/windows.nsi'
    if ($LASTEXITCODE) { throw 'NSIS packaging failed' }
    Get-Item -LiteralPath 'target/release/PaperLoom-x64-setup.exe' | Select-Object FullName,Length
} finally {
    Pop-Location
}
