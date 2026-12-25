<#
.SYNOPSIS
    Fails when other projects' names appear outside the credit files.
.DESCRIPTION
    VIctory Bogdy credits the programs it is based on only in NOTICE*, LICENSE* and licenses\ files.
    Scans the tracked files (git ls-files) for the names below and exits 1 listing each hit.
.PARAMETER Path
    Limit the scan to these repository paths (e.g. scripts, packaging, docs). Default: the whole repository.
.PARAMETER Summary
    Print only the count per top-level folder.
.EXAMPLE
    pwsh scripts\check-names.ps1 -Path scripts,packaging,docs
#>
[CmdletBinding()]
param([string[]]$Path = @('.'), [switch]$Summary)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$root = Split-Path -Parent $PSScriptRoot
$pattern = 'vodka|larp|skuza|darner|foxhound|kerosene|jarvis|oopsmishap|marvisak'
# Credit files (and this check's own list): allowed to name them.
$credits = '(^|/)(NOTICE|LICENSE)[^/]*$|(^|/)licenses/|^scripts/check-names\.ps1$|^crates/bogdy-ultrawide/CREDITS\.txt$'
$hits = @(& git -C $root grep -n -i -I -E $pattern -- @($Path) 2>$null | Where-Object { ($_ -split ':', 2)[0] -notmatch $credits })
if ($LASTEXITCODE -gt 1) { throw 'git grep failed' }
if (!$hits.Count) { Write-Output "names: none outside the credit files ($($Path -join ', '))"; exit 0 }
if ($Summary) {
    $hits | Group-Object { (($_ -split ':', 2)[0] -split '/')[0] } | Sort-Object Count -Descending |
        ForEach-Object { Write-Output ('{0,6}  {1}' -f $_.Count, $_.Name) }
}
else { $hits | ForEach-Object { Write-Output "NAME  $_" } }
Write-Output "names: $($hits.Count) lines outside NOTICE*/LICENSE*/licenses ($($Path -join ', '))"
exit 1
