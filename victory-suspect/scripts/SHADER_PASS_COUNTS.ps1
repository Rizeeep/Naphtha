# SPDX-License-Identifier: GPL-3.0-or-later
# Static instruction counts of the v1.0.1 translator passes over the repository's own synthetic
# shaders (the unit tests of bogdy-shader). Runs the tests once with every switch unset, then once
# per switch set to 1, logging each container the tests finish (SUSPECT_FIXTURE_LOG, see
# crates/bogdy-shader/src/emit/fixture_log.rs), and prints per switch: the containers whose bytes
# changed and the instructions, calls, raw reads and barriers over the containers both runs made.
# Reads no game file and no shader cache. -Baseline <file> compares against an earlier run's log
# (the byte-for-byte check of a change with every switch off).
param(
    [string[]]$Switches = @('SUSPECT_SHADER_SINK_LCA', 'SUSPECT_BOUNDED_LOOPS', 'SUSPECT_SHADER_D2', 'SUSPECT_MESH_FOLD',
        'SUSPECT_SMEM_VEC', 'SUSPECT_WHOLE_WAVES_101', 'SUSPECT_SHADER_PACK_101'),
    [string]$OutDir = (Join-Path ([IO.Path]::GetTempPath()) 'shader-pass-counts'),
    [string]$Baseline = ''
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$engine = Split-Path -Parent $PSScriptRoot
New-Item -ItemType Directory -Force $OutDir | Out-Null
$all = @('SUSPECT_SHADER_PACK_101', 'SUSPECT_SHADER_D2', 'SUSPECT_SHADER_SINK_LCA', 'SUSPECT_BOUNDED_LOOPS', 'SUSPECT_MESH_FOLD',
    'SUSPECT_SMEM_VEC', 'SUSPECT_WHOLE_WAVES_101')

function Invoke-Suite([string]$name, [string]$switch) {
    $log = Join-Path $OutDir "$name.tsv"
    Remove-Item -LiteralPath $log -ErrorAction SilentlyContinue
    foreach ($s in $all) { Remove-Item "Env:$s" -ErrorAction SilentlyContinue }
    if ($switch) { Set-Item "Env:$switch" '1' }
    $env:SUSPECT_FIXTURE_LOG = $log
    Push-Location $engine
    # Cargo writes its progress to stderr: under Windows PowerShell 5 with 'Stop' that would end
    # the script at the first line.
    $before = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        $text = & cargo test -p bogdy-shader --locked --lib 2>&1 | ForEach-Object { "$_" } | Out-String
    } finally {
        $ErrorActionPreference = $before
        Pop-Location
        Remove-Item Env:SUSPECT_FIXTURE_LOG -ErrorAction SilentlyContinue
        if ($switch) { Remove-Item "Env:$switch" -ErrorAction SilentlyContinue }
    }
    $result = ($text -split "`n" | Where-Object { $_ -match '^test result' } | Select-Object -First 1)
    [pscustomobject]@{ Name = $name; Log = $log; Result = "$result".Trim() }
}

function Read-Log([string]$path) {
    $map = @{}
    if (Test-Path -LiteralPath $path) {
        foreach ($line in Get-Content -LiteralPath $path) {
            $f = $line -split "`t"
            if ($f.Count -lt 8) { continue }
            $map["$($f[0])`t$($f[1])"] = [pscustomobject]@{
                Hash = $f[2]; Insts = [int64]$f[3]; Calls = [int64]$f[4]; Reads = [int64]$f[5]; Barriers = [int64]$f[6]
            }
        }
    }
    $map
}

function Compare-Log($base, $run, [string]$name, [string]$result) {
    $same = 0; $changed = 0; $only = 0
    $b = @{ Insts = 0L; Calls = 0L; Reads = 0L; Barriers = 0L }
    $r = @{ Insts = 0L; Calls = 0L; Reads = 0L; Barriers = 0L }
    foreach ($k in $run.Keys) {
        if (-not $base.ContainsKey($k)) { $only++; continue }
        $x = $base[$k]; $y = $run[$k]
        if ($x.Hash -eq $y.Hash) { $same++ } else { $changed++ }
        foreach ($c in 'Insts', 'Calls', 'Reads', 'Barriers') { $b[$c] += $x.$c; $r[$c] += $y.$c }
    }
    $missing = @($base.Keys | Where-Object { -not $run.ContainsKey($_) }).Count
    $pct = if ($b.Insts) { '{0:N2} %' -f (100.0 * ($r.Insts - $b.Insts) / $b.Insts) } else { '-' }
    [pscustomobject]@{
        Run = $name; Same = $same; Changed = $changed; New = $only; Missing = $missing
        Insts = "$($b.Insts) -> $($r.Insts)"; Delta = $pct
        Calls = "$($b.Calls) -> $($r.Calls)"; RawReads = "$($b.Reads) -> $($r.Reads)"
        Barriers = "$($b.Barriers) -> $($r.Barriers)"; Tests = $result
    }
}

$baseRun = Invoke-Suite 'off' ''
$base = Read-Log $baseRun.Log
$rows = @()
if ($Baseline) {
    $rows += Compare-Log (Read-Log $Baseline) $base 'off vs -Baseline' $baseRun.Result
}
$rows += Compare-Log $base $base 'off' $baseRun.Result
foreach ($s in $Switches) {
    $run = Invoke-Suite $s $s
    $rows += Compare-Log $base (Read-Log $run.Log) $s $run.Result
}
$rows | Format-Table -AutoSize | Out-String -Width 400 | Write-Output
Write-Output "Logs: $OutDir"
