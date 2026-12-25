#requires -Version 5.1

<#
.SYNOPSIS
Runs the local checks of a branch without packaging or launching the game, and ends with one line per step.
.DESCRIPTION
Blocking steps (the script exits 1 if one is red):
  - `cargo test --locked -p <crate>` for every crate of the workspace: unit tests, the integration tests
    (bogdy-game settings_golden, bogdy-shader, bogdy) and bogdy-contract.
  - scripts\CHECK_V27_CONTRACT.ps1: the contract against V2.6.0 (needs PowerShell 7 and, for the Linux half, Git Bash).
Steps that never block (said in the summary):
  - known defects: tests marked #[ignore] because of a defect of the engine, run by name. Each is expected to
    fail; one that passes says so, and its #[ignore] is to be taken away.
  - `cargo fmt --all -- --check` and `cargo clippy --workspace --locked`, if installed: the counts are compared
    with the ones of V2.6.0 in scripts\v27-check-baseline.txt.

A target directory shared by several worktrees (CARGO_TARGET_DIR) gives wrong results: their artifacts have the
same names, so a step can run or reuse what another worktree built. Use one target directory per worktree.
.PARAMETER Scope
Kept for compatibility: Runtime and Full run the same steps.
.PARAMETER SkipContract
Leaves the contract out (it takes a few minutes).
.PARAMETER SkipLint
Leaves cargo fmt and cargo clippy out.
.PARAMETER LogDirectory
Where each step's output is kept (default: a folder of its own under the temporary folder).
.EXAMPLE
.\scripts\check.ps1
#>
[CmdletBinding()]
param(
    [ValidateSet('Runtime', 'Full')]
    [string]$Scope = 'Runtime',
    [switch]$SkipContract,
    [switch]$SkipLint,
    [string]$LogDirectory
)

$ErrorActionPreference = 'Stop'

# Every crate of the workspace, the small ones first.
$crates = @(
    'bogdy-core', 'bogdy-pe', 'bogdy-tracy', 'bogdy-deflate', 'bogdy-opus', 'bogdy-pipeline', 'bogdy-formats',
    'bogdy-loader', 'bogdy-ultrawide', 'bogdy-contract', 'bogdy-game', 'bogdy-shader', 'bogdy-gpu', 'bogdy-hle', 'bogdy'
)
# Tests that are #[ignore] because the engine has a defect (not the test): crate, the test's full name, the defect.
# None at present. The prof sampler entry (CONTEXT aligned to 8 bytes) was fixed in V2.7 wave 4; its timing test
# stays #[ignore] and is run by name.
$knownDefects = @()

$repo = (Get-Item -LiteralPath (Join-Path $PSScriptRoot '..')).FullName
$cargo = (Get-Command cargo -CommandType Application | Select-Object -First 1).Source
if (!$LogDirectory) { $LogDirectory = Join-Path ([IO.Path]::GetTempPath()) "victory-check-$PID" }
New-Item -ItemType Directory -Force -Path $LogDirectory | Out-Null
$steps = New-Object System.Collections.Generic.List[object]

function Invoke-Program([string]$Name, [string]$Program, [string[]]$Arguments) {
    # Runs $Program with its output in a file of the step: the exit code, the seconds and the output's lines.
    $safe = ($Name -replace '[^A-Za-z0-9._-]+', '_')
    $out = Join-Path $LogDirectory "$safe.out.txt"
    $err = Join-Path $LogDirectory "$safe.err.txt"
    $quoted = ($Arguments | ForEach-Object { if ($_ -match '\s') { '"' + $_ + '"' } else { $_ } }) -join ' '
    Write-Host "--- $Name : $(Split-Path -Leaf $Program) $quoted"
    $watch = [Diagnostics.Stopwatch]::StartNew()
    $process = Start-Process -FilePath $Program -ArgumentList $quoted -WorkingDirectory $repo -NoNewWindow -Wait -PassThru `
        -RedirectStandardOutput $out -RedirectStandardError $err
    $lines = @(Get-Content -LiteralPath $out) + @(Get-Content -LiteralPath $err)
    [pscustomobject]@{ Exit = $process.ExitCode; Seconds = [int]$watch.Elapsed.TotalSeconds; Lines = $lines; Log = $out }
}

function Add-Step([string]$Name, [string]$State, [string]$Detail, [int]$Seconds, [bool]$Blocking) {
    $steps.Add([pscustomobject]@{ Name = $Name; State = $State; Detail = $Detail; Seconds = $Seconds; Blocking = $Blocking })
    Write-Host ("    {0}: {1}" -f $State, $Detail)
}

function Get-TestCounts([object[]]$Lines) {
    # The sum of cargo's "test result:" lines (one per test program).
    $sum = @{ passed = 0; failed = 0; ignored = 0 }
    foreach ($line in $Lines) {
        if ("$line" -match '^test result: \w+\. (\d+) passed; (\d+) failed; (\d+) ignored; \d+ measured; (\d+) filtered out') {
            # A test that starts its own program again with a filter prints a second result: not a program of cargo's.
            if ([int]$Matches[4] -gt 0) { continue }
            $sum.passed += [int]$Matches[1]; $sum.failed += [int]$Matches[2]; $sum.ignored += [int]$Matches[3]
        }
    }
    $sum
}

function Show-Tail([object[]]$Lines, [int]$Count = 25) {
    $Lines | Select-Object -Last $Count | ForEach-Object { Write-Host "      $_" }
}

$baseline = @{}
$baselineFile = Join-Path $PSScriptRoot 'v27-check-baseline.txt'
if (Test-Path -LiteralPath $baselineFile) {
    foreach ($line in Get-Content -LiteralPath $baselineFile) {
        if ($line -match '^\s*#' -or !$line.Trim()) { continue }
        $parts = $line -split '\|'
        if ($parts.Count -ge 2) { $baseline[$parts[0].Trim()] = [int]$parts[1].Trim() }
    }
}

Write-Host "check.ps1: $repo"
Write-Host "target directory: $(if ($env:CARGO_TARGET_DIR) { "$env:CARGO_TARGET_DIR (CARGO_TARGET_DIR: wrong results if another worktree builds there too)" } else { Join-Path $repo 'target' })"
Write-Host "step output: $LogDirectory"

# ---- tests, crate by crate
foreach ($crate in $crates) {
    $run = Invoke-Program "test $crate" $cargo @('test', '--locked', '-p', $crate)
    $counts = Get-TestCounts $run.Lines
    $detail = "$($counts.passed) passed, $($counts.failed) failed, $($counts.ignored) ignored"
    if ($run.Exit -eq 0) { Add-Step "test $crate" 'GREEN' $detail $run.Seconds $true }
    else {
        $failedTests = @($run.Lines | Where-Object { "$_" -match '^test .+ \.\.\. FAILED' } | ForEach-Object { ("$_" -replace '^test (.+) \.\.\. FAILED.*$', '$1') })
        if ($failedTests.Count) { $detail += ": " + (($failedTests | Select-Object -First 5) -join ', ') } else { $detail += ' (cargo exit ' + $run.Exit + ': did not build or did not run)' }
        Add-Step "test $crate" 'RED' $detail $run.Seconds $true
        Show-Tail $run.Lines
    }
}

# ---- known defects: expected to fail
foreach ($defect in $knownDefects) {
    $name = "known defect: $($defect.Short)"
    $run = Invoke-Program $name $cargo @('test', '--locked', '-p', $defect.Crate, '--lib', '--', '--ignored', '--exact', $defect.Test)
    $counts = Get-TestCounts @($run.Lines | ForEach-Object { "$_" -replace '; \d+ filtered out', '; 0 filtered out' })
    if (($counts.passed + $counts.failed) -eq 0) { Add-Step $name 'ATTN' "the test was not found or did not build: $($defect.Test)" $run.Seconds $false }
    elseif ($run.Exit -ne 0) { Add-Step $name 'KNOWN' "still fails, as expected: $($defect.Why)" $run.Seconds $false }
    else { Add-Step $name 'ATTN' "passes now: take its #[ignore] away and its entry out of check.ps1 ($($defect.Why))" $run.Seconds $false }
}

# ---- the contract against V2.6.0
if ($SkipContract) { Add-Step 'contract V2.7' 'SKIP' '-SkipContract' 0 $false }
else {
    $pwsh = Get-Command pwsh -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
    if (!$pwsh) { Add-Step 'contract V2.7' 'RED' 'PowerShell 7 (pwsh) not found: CHECK_V27_CONTRACT.ps1 needs it' 0 $true }
    else {
        $run = Invoke-Program 'contract V2.7' $pwsh.Source @('-NoProfile', '-File', (Join-Path $PSScriptRoot 'CHECK_V27_CONTRACT.ps1'))
        $last = @($run.Lines | Where-Object { "$_" -match '^v27 contract:' }) | Select-Object -Last 1
        if (!$last) { $last = "no result line (exit $($run.Exit))" }
        if ($run.Exit -eq 0) { Add-Step 'contract V2.7' 'GREEN' "$last" $run.Seconds $true }
        else {
            Add-Step 'contract V2.7' 'RED' "$last" $run.Seconds $true
            $shown = @($run.Lines | Where-Object { "$_" -match '^(FAIL|      )' })
            if (!$shown.Count) { $shown = $run.Lines }
            Show-Tail $shown 40
        }
    }
}

# ---- format and lints: never blocking, compared with the counts of V2.6.0
function Add-Count([string]$Name, [string]$Key, [int]$Count, [string]$Unit, [int]$Seconds) {
    if (!$baseline.ContainsKey($Key)) { Add-Step $Name 'INFO' "$Count $Unit (no count of V2.6.0 in v27-check-baseline.txt)" $Seconds $false }
    elseif ($Count -gt $baseline[$Key]) { Add-Step $Name 'ATTN' "$Count $Unit, more than V2.6.0 ($($baseline[$Key])): the branch adds some" $Seconds $false }
    else { Add-Step $Name 'INFO' "$Count $Unit (V2.6.0: $($baseline[$Key]))" $Seconds $false }
}
if ($SkipLint) { Add-Step 'cargo fmt, cargo clippy' 'SKIP' '-SkipLint' 0 $false }
else {
    $ErrorActionPreference = 'Continue'
    & $cargo fmt --version *> $null
    $hasFmt = $LASTEXITCODE -eq 0
    & $cargo clippy --version *> $null
    $hasClippy = $LASTEXITCODE -eq 0
    $ErrorActionPreference = 'Stop'
    if (!$hasFmt) { Add-Step 'cargo fmt --check' 'SKIP' 'rustfmt is not installed' 0 $false }
    else {
        $run = Invoke-Program 'cargo fmt --check' $cargo @('fmt', '--all', '--', '--check')
        $files = @($run.Lines | Where-Object { "$_" -match '^Diff in (.+?):\d+:?\s*$' } | ForEach-Object { ("$_" -replace '^Diff in (.+?):\d+:?\s*$', '$1') } | Sort-Object -Unique)
        if ($run.Exit -ne 0 -and !$files.Count) { Add-Step 'cargo fmt --check' 'ATTN' "did not run (exit $($run.Exit))" $run.Seconds $false; Show-Tail $run.Lines 8 }
        else { Add-Count 'cargo fmt --check' 'fmt_files' $files.Count 'files differ from rustfmt' $run.Seconds }
    }
    if (!$hasClippy) { Add-Step 'cargo clippy' 'SKIP' 'clippy is not installed' 0 $false }
    else {
        $run = Invoke-Program 'cargo clippy' $cargo @('clippy', '--workspace', '--locked')
        $warnings = 0
        foreach ($line in $run.Lines) { if ("$line" -match '^warning: `.+` \(.+\) generated (\d+) warnings?') { $warnings += [int]$Matches[1] } }
        $errors = @($run.Lines | Where-Object { "$_" -match '^error(\[|:)' }).Count
        if ($run.Exit -ne 0) { Add-Step 'cargo clippy' 'ATTN' "exit $($run.Exit): $errors errors, $warnings warnings (V2.6.0: $($baseline['clippy_warnings']) warnings, 0 errors)" $run.Seconds $false; Show-Tail $run.Lines 12 }
        else { Add-Count 'cargo clippy' 'clippy_warnings' $warnings 'warnings' $run.Seconds }
    }
}

# ---- summary
$colour = @{ GREEN = 'Green'; RED = 'Red'; KNOWN = 'Yellow'; ATTN = 'Yellow'; INFO = 'Gray'; SKIP = 'Gray' }
Write-Host ''
Write-Host '==================== check.ps1: summary ===================='
foreach ($step in $steps) {
    Write-Host ('{0,-6}' -f $step.State) -ForegroundColor $colour[$step.State] -NoNewline
    Write-Host (' {0,-34} {1,5} s  {2}' -f $step.Name, $step.Seconds, $step.Detail)
}
$red = @($steps | Where-Object { $_.State -eq 'RED' })
$attention = @($steps | Where-Object { $_.State -in 'KNOWN', 'ATTN' })
Write-Host '-------------------------------------------------------------'
Write-Host "GREEN and RED block; KNOWN (a recorded defect of the engine), ATTN, INFO and SKIP do not."
if ($red.Count) {
    Write-Host "RESULT: RED. $($red.Count) blocking step(s) failed: $(($red | ForEach-Object { $_.Name }) -join ', ')" -ForegroundColor Red
    exit 1
}
Write-Host "RESULT: GREEN. Every blocking step passed$(if ($attention.Count) { "; $($attention.Count) step(s) to read: $(($attention | ForEach-Object { $_.Name }) -join ', ')" })." -ForegroundColor Green
