param(
    [string]$DynamoExe = (Join-Path (Split-Path -Parent $PSScriptRoot) 'dist\DYNAMO-OS.exe'),
    [int]$RunsPerTask = 3,
    [int]$TimeoutSeconds = 60
)

$ErrorActionPreference = 'Stop'

if ($RunsPerTask -lt 1 -or $RunsPerTask -gt 10) {
    throw 'RunsPerTask must be from 1 to 10.'
}
if ($TimeoutSeconds -lt 5 -or $TimeoutSeconds -gt 600) {
    throw 'TimeoutSeconds must be from 5 to 600.'
}
$DynamoExe = [IO.Path]::GetFullPath($DynamoExe)
if (-not (Test-Path -LiteralPath $DynamoExe -PathType Leaf)) {
    throw "DYNAMO-OS executable was not found: $DynamoExe"
}

$repoRoot = Split-Path -Parent $PSScriptRoot
$manifestPath = Join-Path $PSScriptRoot 'tasks.json'
$taskManifest = Get-Content -LiteralPath $manifestPath -Raw | ConvertFrom-Json
$evalTempRoot = Join-Path $env:TEMP ('DYNAMO-OS-eval-' + [guid]::NewGuid().ToString('N'))
$tempRootFull = [IO.Path]::GetFullPath($env:TEMP).TrimEnd('\') + '\'
$evalTempFull = [IO.Path]::GetFullPath($evalTempRoot)
if (-not $evalTempFull.StartsWith($tempRootFull, [StringComparison]::OrdinalIgnoreCase)) {
    throw 'Refusing to create an evaluation directory outside TEMP.'
}
New-Item -ItemType Directory -Path $evalTempFull | Out-Null

$evidenceDir = Join-Path $evalTempFull 'evidence'
New-Item -ItemType Directory -Path $evidenceDir | Out-Null
$results = [Collections.Generic.List[object]]::new()

function Get-Sha256([string]$Path) {
    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) { return $null }
    return (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
}

function Get-TreeHashes([string]$Root) {
    $base = [IO.Path]::GetFullPath($Root).TrimEnd('\') + '\'
    $map = @{}
    foreach ($file in Get-ChildItem -LiteralPath $Root -File -Recurse -Force) {
        $relative = $file.FullName.Substring($base.Length).Replace('\', '/')
        $map[$relative] = (Get-Sha256 $file.FullName)
    }
    return $map
}

function Assert-Hash([string]$Path, [string]$Expected, [string]$Label) {
    $actual = Get-Sha256 $Path
    if ($actual -ne $Expected.ToLowerInvariant()) {
        throw "$Label hash mismatch: $Path (expected $Expected, got $actual)"
    }
}

function Quote-NativeArgument([string]$Value) {
    if ($Value.Length -gt 0 -and $Value -notmatch '[\s"]') { return $Value }
    $builder = [Text.StringBuilder]::new()
    [void]$builder.Append('"')
    $slashes = 0
    foreach ($character in $Value.ToCharArray()) {
        if ($character -eq '\') {
            $slashes++
            continue
        }
        if ($character -eq '"') {
            [void]$builder.Append(('\' * (($slashes * 2) + 1)))
            [void]$builder.Append('"')
        } else {
            [void]$builder.Append(('\' * $slashes))
            [void]$builder.Append($character)
        }
        $slashes = 0
    }
    [void]$builder.Append(('\' * ($slashes * 2)))
    [void]$builder.Append('"')
    return $builder.ToString()
}

function Invoke-Dynamo([string[]]$Arguments, [bool]$Approve, [string]$EvidencePath) {
    $info = [Diagnostics.ProcessStartInfo]::new()
    $info.FileName = $DynamoExe
    $info.Arguments = (($Arguments | ForEach-Object { Quote-NativeArgument ([string]$_) }) -join ' ')
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $info.RedirectStandardInput = $true
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    $process = [Diagnostics.Process]::new()
    $process.StartInfo = $info
    if (-not $process.Start()) { throw 'Could not start DYNAMO-OS.' }
    $stdoutTask = $process.StandardOutput.ReadToEndAsync()
    $stderrTask = $process.StandardError.ReadToEndAsync()
    if ($Approve) { $process.StandardInput.WriteLine('APPLY') }
    $process.StandardInput.Close()
    if (-not $process.WaitForExit($TimeoutSeconds * 1000)) {
        try { $process.Kill() } catch { }
        throw "DYNAMO-OS exceeded the $TimeoutSeconds second task timeout."
    }
    $stdout = $stdoutTask.Result
    $stderr = $stderrTask.Result
    @("EXIT $($process.ExitCode)", $stdout, 'STDERR:', $stderr) | Set-Content -LiteralPath $EvidencePath -Encoding UTF8
    if ($process.ExitCode -ne 0) {
        throw "DYNAMO-OS exited $($process.ExitCode): $stderr $stdout"
    }
    return $stdout
}

function Get-ExpectedManifest($Task) {
    $path = Join-Path $repoRoot ($Task.manifest.Replace('/', '\'))
    if (-not (Test-Path -LiteralPath $path -PathType Leaf)) {
        throw "Expected-result manifest missing: $path"
    }
    return Get-Content -LiteralPath $path -Raw | ConvertFrom-Json
}

function Verify-Backup([string]$Root, $Item) {
    $backupRoot = Join-Path $Root '.dynamo-backups'
    $matches = @(Get-ChildItem -LiteralPath $backupRoot -File -Recurse -Force -ErrorAction SilentlyContinue |
        Where-Object { $_.Name -ceq [IO.Path]::GetFileName($Item.source) -and (Get-Sha256 $_.FullName) -eq $Item.sha256.ToLowerInvariant() })
    if ($matches.Count -ne 1) { throw "Expected exactly one matching backup for $($Item.source), found $($matches.Count)." }
}

function Verify-Task([string]$TaskId, [string]$Root, [string]$ArchivePath, $Expected, [string]$Output) {
    switch ($TaskId) {
        'files-01-rename-batch' {
            foreach ($item in $Expected.before) {
                $source = Join-Path $Root ($item.source.Replace('/', '\'))
                $destination = Join-Path $Root ($item.destination.Replace('/', '\'))
                if (Test-Path -LiteralPath $source) { throw "Rename source remains: $source" }
                Assert-Hash $destination $item.sha256 $item.destination
                Verify-Backup $Root $item
            }
            foreach ($item in $Expected.nested_unchanged) {
                Assert-Hash (Join-Path $Root ($item.path.Replace('/', '\'))) $item.sha256 $item.path
            }
            $direct = @(Get-ChildItem -LiteralPath $Root -File | Select-Object -ExpandProperty Name | Sort-Object)
            $wanted = @(@($Expected.before | ForEach-Object { $_.destination }) | Sort-Object)
            if (($direct -join '|') -ne ($wanted -join '|')) { throw 'Renamed direct-file list differs from the manifest.' }
        }
        'files-02-sort-by-type' {
            foreach ($item in $Expected.expected_moves) {
                $source = Join-Path $Root ($item.source.Replace('/', '\'))
                $destination = Join-Path $Root ($item.destination.Replace('/', '\'))
                if (Test-Path -LiteralPath $source) { throw "Sorted source remains: $source" }
                Assert-Hash $destination $item.sha256 $item.destination
                Verify-Backup $Root $item
            }
            foreach ($item in $Expected.nested_unchanged) {
                Assert-Hash (Join-Path $Root ($item.path.Replace('/', '\'))) $item.sha256 $item.path
            }
            $direct = @(Get-ChildItem -LiteralPath $Root -File | Select-Object -ExpandProperty Name)
            if ($direct.Count -ne 0) { throw "Expected no direct files after sort; found $($direct -join ', ')." }
        }
        'files-03-largest' {
            $rows = @([regex]::Matches($Output, '(?m)^\s*(?<size>\d+)\s+(?<path>.+?)\s*$') | ForEach-Object {
                [pscustomobject]@{ size = [int64]$_.Groups['size'].Value; path = $_.Groups['path'].Value.Trim() }
            })
            if ($rows.Count -ne $Expected.expected_top_ten.Count) { throw "Expected $($Expected.expected_top_ten.Count) largest-file rows, found $($rows.Count)." }
            for ($i = 0; $i -lt $rows.Count; $i++) {
                $item = $Expected.expected_top_ten[$i]
                $expectedPath = [IO.Path]::GetFullPath((Join-Path $Root ($item.path.Replace('/', '\'))))
                if ([IO.Path]::GetFullPath($rows[$i].path) -ne $expectedPath -or $rows[$i].size -ne $item.size_bytes) {
                    throw "Largest-file row $i differs from manifest: $($rows[$i].path) ($($rows[$i].size))."
                }
                if ($i -gt 0 -and $rows[$i - 1].size -lt $rows[$i].size) { throw 'Largest-file rows are not sorted by descending size.' }
            }
        }
        'files-04-zip' {
            if (-not (Test-Path -LiteralPath $ArchivePath -PathType Leaf)) { throw "Archive missing: $ArchivePath" }
            Add-Type -AssemblyName System.IO.Compression.FileSystem
            $zip = [IO.Compression.ZipFile]::OpenRead($ArchivePath)
            try {
                $entries = @($zip.Entries | Where-Object { -not [string]::IsNullOrEmpty($_.Name) })
                $expectedNames = @($Expected.expected_members | ForEach-Object { $_.path.Replace('\', '/') } | Sort-Object)
                $actualNames = @($entries | ForEach-Object { $_.FullName.Replace('\', '/') } | Sort-Object)
                if (($actualNames -join '|') -ne ($expectedNames -join '|')) { throw 'Archive member list differs from manifest.' }
                foreach ($item in $Expected.expected_members) {
                    $entryName = $item.path.Replace('\', '/')
                    $entry = @($entries | Where-Object { $_.FullName.Replace('\', '/') -ceq $entryName })
                    if ($entry.Count -ne 1) { throw "Expected exactly one ZIP member $entryName." }
                    $stream = $entry[0].Open()
                    try {
                        $sha = [Security.Cryptography.SHA256]::Create()
                        try { $hash = ([BitConverter]::ToString($sha.ComputeHash($stream)) -replace '-', '').ToLowerInvariant() }
                        finally { $sha.Dispose() }
                    } finally { $stream.Dispose() }
                    if ($hash -ne $item.sha256.ToLowerInvariant()) { throw "ZIP member hash mismatch: $entryName" }
                }
            } finally { $zip.Dispose() }
        }
        'files-05-find-text' {
            $actual = @{}
            foreach ($match in [regex]::Matches($Output, '(?m)^(?<path>.+):(?<lines>\d+(?:,\d+)*)\s*$')) {
                $path = [IO.Path]::GetFullPath($match.Groups['path'].Value.Trim())
                if (-not $path.StartsWith(([IO.Path]::GetFullPath($Root).TrimEnd('\') + '\'), [StringComparison]::OrdinalIgnoreCase)) {
                    throw "Find-text returned a path outside the fixture: $path"
                }
                $relative = $path.Substring([IO.Path]::GetFullPath($Root).TrimEnd('\').Length + 1).Replace('\', '/')
                $actual[$relative] = @($match.Groups['lines'].Value.Split(',') | ForEach-Object { [int]$_ })
            }
            if ($actual.Count -ne $Expected.expected_matches.Count) { throw "Expected $($Expected.expected_matches.Count) text matches, found $($actual.Count)." }
            foreach ($item in $Expected.expected_matches) {
                if (-not $actual.ContainsKey($item.path)) { throw "Expected text match missing: $($item.path)" }
                if (($actual[$item.path] -join ',') -ne (@($item.lines) -join ',')) { throw "Line-number mismatch for $($item.path)." }
                Assert-Hash (Join-Path $Root ($item.path.Replace('/', '\'))) $item.sha256 $item.path
            }
        }
        default { throw "No verifier exists for $TaskId" }
    }
}

$fileTasks = @($taskManifest.tasks | Where-Object { $_.group -eq 'files' })
foreach ($task in $fileTasks) {
    $sourceRoot = Join-Path $repoRoot ($task.fixture.Replace('/', '\'))
    if (-not (Test-Path -LiteralPath $sourceRoot -PathType Container)) { throw "Fixture missing: $sourceRoot" }
    $expected = Get-ExpectedManifest $task
    $canonicalBefore = Get-TreeHashes $sourceRoot

    for ($run = 1; $run -le $RunsPerTask; $run++) {
        $runDir = Join-Path $evalTempFull (Join-Path $task.id ("run-{0:D2}" -f $run))
        New-Item -ItemType Directory -Path $runDir -Force | Out-Null
        $workingRoot = Join-Path $runDir ([IO.Path]::GetFileName($sourceRoot))
        Copy-Item -LiteralPath $sourceRoot -Destination $workingRoot -Recurse
        $archive = Join-Path $runDir 'zip-source-eval.zip'
        $evidencePath = Join-Path $evidenceDir ("{0}-run-{1:D2}.txt" -f $task.id, $run)

        switch ($task.id) {
            'files-01-rename-batch' { $commandArguments = @('files', 'rename-prefix', $workingRoot, 'eval_'); $approve = $true }
            'files-02-sort-by-type' { $commandArguments = @('files', 'sort-by-type', $workingRoot); $approve = $true }
            'files-03-largest' { $commandArguments = @('files', 'largest', $workingRoot, '--count', '10'); $approve = $false }
            'files-04-zip' { $commandArguments = @('files', 'zip', $workingRoot, $archive); $approve = $true }
            'files-05-find-text' { $commandArguments = @('files', 'find-text', $workingRoot, [string]$expected.query); $approve = $false }
            default { throw "Unknown file evaluation task $($task.id)" }
        }

        $started = [Diagnostics.Stopwatch]::StartNew()
        try {
            $output = Invoke-Dynamo $commandArguments $approve $evidencePath
            Verify-Task $task.id $workingRoot $archive $expected $output
            $status = 'pass'
            $message = 'all manifest checks passed'
        } catch {
            $status = 'fail'
            $message = $_.Exception.Message
            Add-Content -LiteralPath $evidencePath -Value ("`nVERIFY FAILURE: $message") -Encoding UTF8
        }
        $started.Stop()
        $results.Add([pscustomobject]@{
            task_id = $task.id
            run = $run
            status = $status
            elapsed_ms = $started.ElapsedMilliseconds
            details = $message
            evidence = $evidencePath
        })
    }
    $canonicalAfter = Get-TreeHashes $sourceRoot
    if ($canonicalBefore.Count -ne $canonicalAfter.Count) {
        throw "Canonical fixture changed during evaluation: $sourceRoot"
    }
    foreach ($relative in $canonicalBefore.Keys) {
        if (-not $canonicalAfter.ContainsKey($relative) -or $canonicalAfter[$relative] -ne $canonicalBefore[$relative]) {
            throw "Canonical fixture changed during evaluation: $sourceRoot ($relative)"
        }
    }
}

$resultsPath = Join-Path $evidenceDir 'results.json'
$results | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath $resultsPath -Encoding UTF8
$results | Format-Table -AutoSize task_id, run, status, elapsed_ms, details
Write-Output "Evaluation copies and evidence were preserved under: $evalTempFull"
Write-Output "Machine-readable results: $resultsPath"
if (@($results | Where-Object status -ne 'pass').Count -gt 0) { exit 1 }

