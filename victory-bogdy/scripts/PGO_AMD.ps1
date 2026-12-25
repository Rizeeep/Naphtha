# VIctory Bogdy V2.8: the PGO (profile-guided optimisation) pipeline in three steps around BUILD_AMD.ps1 -Pgo.
# Nothing here is the release build: a PGO exe is only published after an A/B win (docs\v2.7\PGO.md).
#   -Step Status    what is there: llvm-profdata, the instrumented exe, the profile files, the merged profile.
#   -Step Generate  builds the instrumented exe (BUILD_AMD.ps1 -Pgo Generate) and remembers its folder.
#   -Step Train     starts ONE training session with that exe through PLAY_AMD.ps1, with LLVM_PROFILE_FILE set
#                   (continuous mode, %c; -NoContinuous for the fallback where the exe writes its profile at the end).
#                   Needs the player: play 15-30 min of normal play, then close the game from its menu.
#   -Step Use       merges the profile files and builds the optimised exe (BUILD_AMD.ps1 -Pgo Use).
# The game directory and the other PLAY_AMD.ps1 values are the ones PLAY_AMD.ps1 finds by itself (or -GameDirectory).
param(
    [Parameter(Mandatory)][ValidateSet('Status', 'Generate', 'Train', 'Use')][string]$Step,
    [ValidateSet('generic', 'x86-64-v3', 'znver2')][string]$CpuTarget = 'x86-64-v3',
    [string]$GameDirectory,
    [switch]$NoContinuous
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$root = Split-Path -Parent $PSScriptRoot
$pgoDir = Join-Path $root "build\pgo\$CpuTarget"
$pgoRaw = Join-Path $pgoDir 'raw'
$lastExe = Join-Path $pgoDir 'instrumented-exe.txt'

function Get-PgoProfdata {
    Push-Location $root
    try {
        $sysroot = (& rustc --print sysroot).Trim()
        $hostTriple = ((@(& rustc -vV) | Where-Object { $_ -like 'host:*' } | Select-Object -First 1) -replace '^host:\s*', '').Trim()
    } finally { Pop-Location }
    $tool = Join-Path $sysroot "lib\rustlib\$hostTriple\bin\llvm-profdata.exe"
    if (Test-Path -LiteralPath $tool) { return $tool }
    return $null
}

function Get-PgoInstrumentedExe {
    if (!(Test-Path -LiteralPath $lastExe)) { return $null }
    $exe = (Get-Content -LiteralPath $lastExe -Raw).Trim()
    if ($exe -and (Test-Path -LiteralPath $exe)) { return $exe }
    return $null
}

switch ($Step) {
    'Status' {
        $tool = Get-PgoProfdata
        Write-Host "llvm-profdata: $(if ($tool) { $tool } else { "missing: run 'rustup component add llvm-tools' in $root" })"
        $exe = Get-PgoInstrumentedExe
        Write-Host "instrumented exe: $(if ($exe) { $exe } else { 'none (run -Step Generate)' })"
        $raws = @(Get-ChildItem -LiteralPath $pgoRaw -Filter '*.profraw' -File -ErrorAction SilentlyContinue)
        $bytes = 0L; foreach ($r in $raws) { $bytes += $r.Length }
        $mb = [Math]::Round($bytes / 1MB, 1)
        Write-Host "profile files: $($raws.Count) ($mb MB) in $pgoRaw"
        $merged = Join-Path $pgoDir 'merged.profdata'
        Write-Host "merged profile: $(if (Test-Path -LiteralPath $merged) { $merged } else { 'none' })"
    }
    'Generate' {
        if (!(Get-PgoProfdata)) { throw "llvm-profdata missing: run 'rustup component add llvm-tools' in $root first (needed by -Step Use)." }
        & pwsh -NoProfile -File (Join-Path $PSScriptRoot 'BUILD_AMD.ps1') -CpuTarget $CpuTarget -Pgo Generate | Tee-Object -Variable lines | Write-Host
        if ($LASTEXITCODE) { throw "BUILD_AMD.ps1 -Pgo Generate failed ($LASTEXITCODE)" }
        $built = ($lines | Where-Object { "$_" -like 'BUILT=*' } | Select-Object -Last 1) -replace '^BUILT=', ''
        if (!$built) { throw 'BUILD_AMD.ps1 printed no BUILT= line' }
        New-Item -ItemType Directory -Force $pgoDir | Out-Null
        Join-Path $built 'victory-amd.exe' | Set-Content -LiteralPath $lastExe -Encoding utf8
        Write-Host "Next: pwsh -File scripts\PGO_AMD.ps1 -Step Train   (one normal session, then close the game from its menu)"
    }
    'Train' {
        $exe = Get-PgoInstrumentedExe
        if (!$exe) { throw 'No instrumented exe: run -Step Generate first.' }
        New-Item -ItemType Directory -Force $pgoRaw | Out-Null
        $name = if ($NoContinuous) { 'victory-%p.profraw' } else { 'victory-%p%c.profraw' }
        $env:LLVM_PROFILE_FILE = Join-Path $pgoRaw $name
        Write-Host "PGO training: LLVM_PROFILE_FILE=$env:LLVM_PROFILE_FILE"
        Write-Host 'The instrumented exe is slower: that is expected and is not a measurement. Play 15-30 min (loading, city,'
        Write-Host 'driving, some interiors), then close the game from its menu.'
        $play = @{ Executable = $exe }
        if ($GameDirectory) { $play['GameDirectory'] = $GameDirectory }
        try { & (Join-Path $PSScriptRoot 'PLAY_AMD.ps1') @play }
        finally { Remove-Item Env:LLVM_PROFILE_FILE -ErrorAction SilentlyContinue }
        $raws = @(Get-ChildItem -LiteralPath $pgoRaw -Filter '*.profraw' -File -ErrorAction SilentlyContinue | Where-Object Length -gt 0)
        if ($raws.Count) { Write-Host "PGO: $($raws.Count) profile file(s) written. Next: pwsh -File scripts\PGO_AMD.ps1 -Step Use" }
        elseif ($NoContinuous) { Write-Warning 'PGO: no profile file. The exe did not reach its normal end (crash?): train again.' }
        else { Write-Warning 'PGO: no profile file with continuous mode. Train again with -NoContinuous (the exe then writes it at the end).' }
    }
    'Use' {
        & pwsh -NoProfile -File (Join-Path $PSScriptRoot 'BUILD_AMD.ps1') -CpuTarget $CpuTarget -Pgo Use
        if ($LASTEXITCODE) { throw "BUILD_AMD.ps1 -Pgo Use failed ($LASTEXITCODE)" }
        Write-Host 'Next: A/B against the normal build of the same commit (same route, 3 runs each, FRAME_STATS.ps1) before any use.'
    }
}
