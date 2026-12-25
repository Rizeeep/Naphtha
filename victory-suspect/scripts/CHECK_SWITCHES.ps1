# SPDX-License-Identifier: GPL-3.0-or-later
# engine-switches.txt is the list of SUSPECT_* names the engine reads (the launcher's tests read it).
# Exit 1 when it is stale; -Update writes it from crates\ and apps\.
param([switch]$Update)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$root = Split-Path -Parent $PSScriptRoot
$engine = (& git -C $root grep -ohE 'SUSPECT_[A-Z0-9_]+' -- 'crates/*.rs' 'apps/*.rs') | Sort-Object -Unique
if ($LASTEXITCODE -ne 0 -or !$engine) { throw 'Engine switch scan failed' }
$list = Join-Path $PSScriptRoot 'engine-switches.txt'
if ($Update) { [IO.File]::WriteAllText($list, (($engine -join "`n") + "`n")); return }
$loose = Compare-Object $engine @(Get-Content -LiteralPath $list | Where-Object { $_ })
if ($loose) { $loose | Format-Table -AutoSize | Out-String | Write-Output; throw 'engine-switches.txt is stale: run CHECK_SWITCHES.ps1 -Update' }
Write-Output "$($engine.Count) switches"