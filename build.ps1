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
if (-not (Test-Path -LiteralPath $sourceExe -PathType Leaf)) {
    throw "Release executable was not found at $sourceExe"
}
# Stage the copy first so an interrupted copy cannot truncate the current release.
$stagedExe = Join-Path $distDir ("DYNAMO-OS-stage-" + [guid]::NewGuid().ToString('N') + '.exe')
$backupExe = "$stagedExe.bak"
Copy-Item -LiteralPath $sourceExe -Destination $stagedExe
try {
    if (Test-Path -LiteralPath $destinationExe) {
        [System.IO.File]::Replace($stagedExe, $destinationExe, $backupExe)
    } else {
        [System.IO.File]::Move($stagedExe, $destinationExe)
    }
} catch [System.IO.IOException] {
    $destinationExe = Join-Path $distDir ("DYNAMO-OS-" + (Get-Date -Format 'yyyyMMdd-HHmmss') + '.exe')
    if (Test-Path -LiteralPath $destinationExe) {
        $destinationExe = Join-Path $distDir ("DYNAMO-OS-" + [guid]::NewGuid().ToString('N') + '.exe')
    }
    [System.IO.File]::Move($stagedExe, $destinationExe)
} finally {
    if (Test-Path -LiteralPath $stagedExe) {
        Remove-Item -LiteralPath $stagedExe -Force
    }
    if (Test-Path -LiteralPath $backupExe) {
        try {
            Remove-Item -LiteralPath $backupExe -Force
        } catch {
            Write-Warning "Previous executable is still in use. Backup retained at $backupExe"
        }
    }
}
Write-Output "Built $destinationExe"
Get-FileHash -LiteralPath $destinationExe -Algorithm SHA256 | Format-List Algorithm, Hash, Path
