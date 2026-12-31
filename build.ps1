$ErrorActionPreference = 'Stop'

$toolchainBin = 'C:\msys64\ucrt64\bin'
if (-not (Test-Path -LiteralPath (Join-Path $toolchainBin 'gcc.exe'))) {
    throw "64-bit MSYS2 UCRT GCC was not found at $toolchainBin"
}

$env:Path = "$toolchainBin;$env:Path"
Push-Location $PSScriptRoot
cargo +stable-x86_64-pc-windows-gnu build --release
if ($LASTEXITCODE -ne 0) {
    Pop-Location
    exit $LASTEXITCODE
}
Pop-Location

$distDir = Join-Path $PSScriptRoot 'dist'
New-Item -ItemType Directory -Path $distDir -Force | Out-Null
$sourceExe = Join-Path $PSScriptRoot 'target\release\dynamo-os.exe'
$destinationExe = Join-Path $distDir 'DYNAMO-OS.exe'
try {
    Copy-Item -LiteralPath $sourceExe -Destination $destinationExe -Force
} catch [System.IO.IOException] {
    $destinationExe = Join-Path $distDir ("DYNAMO-OS-" + (Get-Date -Format 'yyyyMMdd-HHmmss') + '.exe')
    Copy-Item -LiteralPath $sourceExe -Destination $destinationExe
}
Write-Output "Built $destinationExe"
