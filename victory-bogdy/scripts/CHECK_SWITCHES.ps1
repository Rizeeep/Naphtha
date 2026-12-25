# VIctory Bogdy V2.6: every switch PLAY_AMD.ps1 lets through (launcher keys of VICTORY_LAUNCHER_SWITCHES and the
# BOGDY_* the start scripts set) must be read by the engine, and (with -LauncherRoot) every key the launcher writes
# must be accepted by PLAY_AMD.ps1. Exit 1 lists what is loose.
# -ScriptsDirectory: check other copies of the start scripts (default: this folder).
# -Update: write engine-switches.txt (the BOGDY_ names the engine reads; ENV_AMD.ps1 keeps a caller's
# value of these, issue #170) from crates/ and apps/. Without it a stale list is reported.
param([string]$LauncherRoot, [string]$ScriptsDirectory = $PSScriptRoot, [switch]$Update)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$root = Split-Path -Parent $PSScriptRoot
# The launcher keys are parsed in ENV_AMD.ps1 (shared by PLAY_AMD.ps1 and PREPARE_AMD.ps1).
$play = ('PLAY_AMD.ps1', 'ENV_AMD.ps1' | ForEach-Object { Join-Path $ScriptsDirectory $_ } | Where-Object { Test-Path -LiteralPath $_ } | ForEach-Object { Get-Content -LiteralPath $_ -Raw }) -join "`n"
$engine = (& git -C $root grep -ohE 'BOGDY_[A-Z0-9_]+' -- 'crates/*.rs' 'apps/*.rs') | Sort-Object -Unique
if ($LASTEXITCODE -ne 0 -or !$engine) { throw "Engine switch scan failed" }
$loose = [System.Collections.Generic.List[string]]::new()
$listFile = Join-Path $ScriptsDirectory 'engine-switches.txt'
if ($Update) { [IO.File]::WriteAllText($listFile, (($engine -join "`r`n") + "`r`n")) }
elseif (!(Test-Path -LiteralPath $listFile) -or (Compare-Object $engine @(Get-Content -LiteralPath $listFile | Where-Object { $_ }))) {
    $loose.Add('engine-switches.txt is not the list of switches the engine reads: run CHECK_SWITCHES.ps1 -Update')
}

# Launcher keys PLAY_AMD accepts: `$k -in @('A','B')` and `$k -eq 'C'`.
$keys = [System.Collections.Generic.HashSet[string]]::new()
foreach ($m in [regex]::Matches($play, "\`$k -in @\(([^)]*)\)")) { foreach ($q in [regex]::Matches($m.Groups[1].Value, "'([A-Z0-9_]+)'")) { [void]$keys.Add($q.Groups[1].Value) } }
foreach ($m in [regex]::Matches($play, "\`$k -eq '([A-Z0-9_]+)'")) { [void]$keys.Add($m.Groups[1].Value) }
# Keys PLAY_AMD turns into the engine's command line instead of a BOGDY_ variable.
$cli = @('STREAM_BUDGET_MB', 'CARD_BUDGET_MB')
foreach ($k in $keys) {
    if ($k -in $cli) { continue }
    if ("BOGDY_$k" -notin $engine) { $loose.Add("launcher key $k -> BOGDY_${k}: the engine does not read it") }
}
if (!$keys.Count) { throw "Cannot parse the launcher keys" }
# Every BOGDY_ the start scripts set themselves (fixed blocks, `$env:BOGDY_X`, `Set-Item "env:BOGDY_X"` and
# `foreach ($name in 'A','B') { Set-Item "env:BOGDY_$name" ... }`) must be read by the engine too, and every
# VICTORY_ they set must be read by the engine or by a script.
$scripts = 'PLAY_AMD.ps1', 'PREPARE_AMD.ps1', 'ENV_AMD.ps1' | ForEach-Object { Join-Path $ScriptsDirectory $_ } | Where-Object { Test-Path -LiteralPath $_ }
$allText = ($scripts | ForEach-Object { Get-Content -LiteralPath $_ -Raw }) -join "`n"
$engineVictory = (& git -C $root grep -ohE 'VICTORY_[A-Z0-9_]+' -- 'crates/*.rs' 'apps/*.rs') | Sort-Object -Unique
# VICTORY_ variables the scripts themselves turn into engine arguments.
$scriptRead = 'VICTORY_STREAM_BUDGET_MB', 'VICTORY_CARD_BUDGET_MB', 'VICTORY_GAME_DIR'
# VICTORY_FORCE_<KEY>: the engine builds the name from the row's key (settings.rs force_var), so the schema's list counts.
$schema = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'settings.schema.json') -Raw -Encoding UTF8 | ConvertFrom-Json
$forced = @($schema.settings | ForEach-Object { $_.force_env } | Where-Object { $_ })
$fixed = 0
foreach ($file in $scripts) {
    $text = Get-Content -LiteralPath $file -Raw
    $leaf = Split-Path -Leaf $file
    $set = [System.Collections.Generic.HashSet[string]]::new()
    $code = [regex]::Replace($text, '(?m)^\s*#.*$', '')
    # $env:BOGDY_X / env:BOGDY_X, and quoted 'BOGDY_X' names (tables of defaults).
    foreach ($m in [regex]::Matches($code, "env:(BOGDY_[A-Z0-9_]+)|'(BOGDY_[A-Z0-9_]+)'")) { [void]$set.Add($m.Groups[1].Value + $m.Groups[2].Value) }
    foreach ($m in [regex]::Matches($text, 'foreach \(\$name in ([^)]*)\) \{[^}]*env:BOGDY_\$name')) {
        foreach ($q in [regex]::Matches($m.Groups[1].Value, "'([A-Z0-9_]+)'")) { [void]$set.Add("BOGDY_$($q.Groups[1].Value)") }
    }
    foreach ($n in $set) { $fixed++; if ($n -notin $engine) { $loose.Add("${leaf} sets ${n}: the engine does not read it") } }
    foreach ($m in [regex]::Matches($text, '\$env:(VICTORY_[A-Z0-9_]+)\s*=(?!=)')) {
        $n = $m.Groups[1].Value
        if ($n -notin $engineVictory -and $n -notin $scriptRead -and $n -notin $forced) { $loose.Add("${leaf} sets ${n}: nothing reads it") }
    }
    # A name built at run time cannot be checked: list the names literally.
    foreach ($m in [regex]::Matches($code, '"env:BOGDY_\$\(')) { $loose.Add("${leaf} sets a BOGDY_ name built at run time: list it literally") }
}
if (!$fixed) { throw 'Cannot parse the scripts'' own BOGDY_ switches' }
if ($LauncherRoot) {
    # Scan switch producers, including prefixed environment pairs and appended keys.
    # F10 settings and unit-test fixtures use a separate protocol.
    $src = Join-Path $LauncherRoot 'launcher/src-tauri/src'
    if (!(Test-Path $src)) { $src = Join-Path $LauncherRoot 'src-tauri/src' }
    $producers = @{
        'lib.rs' = @('vendor_switches','frame_generator_env','launcher_switches','v20_play_options','engine_env')
        'memory.rs' = @('plan')
    }
    $written = foreach ($file in $producers.Keys) {
        $rust = Get-Content -Raw -LiteralPath (Join-Path $src $file)
        foreach ($fn in $producers[$file]) {
            $body = [regex]::Match($rust, "(?ms)^(?:pub )?fn $fn\(.*?^\}")
            if (!$body.Success) { throw "Cannot find $file function $fn" }
            foreach ($m in [regex]::Matches($body.Value, '"(?:;?([A-Z0-9_]+)=|BOGDY_([A-Z0-9_]+)")')) {
                $m.Groups[1].Value + $m.Groups[2].Value
            }
        }
    }
    if (!$written) { throw 'No launcher switches found' }
    $written = $written | Sort-Object -Unique
    Write-Output "Launcher producers: $($written -join ', ')"
    foreach ($w in $written) { if ($w -notin $keys) { $loose.Add("the launcher writes $w; PLAY_AMD.ps1 drops it") } }
    # Launcher 2.2.0: switches sent as their own BOGDY_ variable (`pub const ENV_KEY: &str = "BOGDY_X"`, e.g. the
    # PS5 preset in ps5.rs): ENV_AMD.ps1 keeps them only when the engine reads them (engine-switches.txt).
    $direct = foreach ($file in Get-ChildItem -LiteralPath $src -Filter '*.rs' -File) {
        foreach ($m in [regex]::Matches((Get-Content -Raw -LiteralPath $file.FullName), 'pub const ENV_KEY: &str = "(BOGDY_[A-Z0-9_]+)"')) { $m.Groups[1].Value }
    }
    $direct = @($direct | Sort-Object -Unique)
    if ('BOGDY_PRESET_PS5' -notin $direct) { throw 'Cannot find the launcher''s PS5 preset switch (ps5.rs ENV_KEY)' }
    Write-Output "Launcher direct switches: $($direct -join ', ')"
    foreach ($d in $direct) { if ($d -notin $engine) { $loose.Add("the launcher sends $d; the engine does not read it, ENV_AMD.ps1 drops it") } }
}
# The Linux start scripts (linux\) are a port of the Windows ones: they must still give the same environment.
if (!$Update -and $ScriptsDirectory -eq $PSScriptRoot -and (Test-Path -LiteralPath (Join-Path $root 'linux\env_amd.sh'))) {
    & (Get-Process -Id $PID).Path -NoProfile -File (Join-Path $PSScriptRoot 'CHECK_LINUX_PARITY.ps1') | ForEach-Object {
        if ($_ -like 'DRIFT*') { $loose.Add($_) } else { Write-Output $_ }
    }
    if ($LASTEXITCODE -ne 0 -and !($loose -like 'DRIFT*')) { $loose.Add('CHECK_LINUX_PARITY.ps1 failed') }
}
if ($loose.Count) { $loose | ForEach-Object { Write-Output "LOOSE  $_" }; exit 1 }
Write-Output "switches: $($keys.Count) launcher keys and $fixed switches the scripts set all reach the engine"
