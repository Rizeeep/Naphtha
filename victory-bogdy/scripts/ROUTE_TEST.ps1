#Requires -Version 7
<#
.SYNOPSIS
VIctory Bogdy V2.8: repeatable test route. Every run of a scene starts from the same save, with no crowds or
traffic, plays the same recorded pad route timed from the world's first tick, and leaves its log, frame CSV and
marks in a folder Comparar-V28.ps1 / FRAME_STATS.ps1 read. Opt-in tool: nothing here runs in normal play.

.DESCRIPTION
Idea and method ported from vodka-rdna 8dda648 / 9d43c75 / 14f0cd4 / c3326b5 (GPL-3.0): the engine side is
BOGDY_INPUT_RECORD (crates/bogdy-hle/src/modules/gameinput/record.rs), BOGDY_INPUT_SCRIPT with `w<seconds>`,
`until-world`, `mark`, `shot` and `done` (script.rs) and the first in-game tick (crates/bogdy-hle/src/world.rs).

A scene pack (on your PC, never in the repository):
  <Pack>\<scene>\data\       frozen copy of the data folder (saves + settings.ini), saved at the start spot
  <Pack>\<scene>\route.txt   the route (recorded with -Record, or written by hand: route-test-example.txt)
  <Pack>\<scene>\scene.ini   optional: NAME=value lines set for every run of the scene (BOGDY_..., VICTORY_...)

Once per scene:
  1. Play normally to the start spot, save the game there (in-game save), close the game.
  2. ROUTE_TEST.ps1 -Pack D:\rutas -Scene ciudad -Freeze            (copies your data folder into the scene)
  3. ROUTE_TEST.ps1 -Pack D:\rutas -Scene ciudad -Record -PlayArgs @('-GameDirectory','D:\Games\Title')
     The game starts from the frozen save; press A at the start screen, play the route with the controller (or
     the keyboard: what reaches the game as the pad is recorded; mouse look is not), then close the game.
     A `done` line is added 2 s after the last recorded step. Add `w<seconds> mark <label>` lines to split it.
Each measurement (the same for every version; -Label names the variant, A/B/PS5 as in Comparar-V28.ps1):
  ROUTE_TEST.ps1 -Pack D:\rutas -Scene ciudad -Runs 3 -Label A -PlayArgs @('-GameDirectory','D:\Games\Title')
  then: Comparar-V28.ps1 -LogsDir <the printed folder> -SkipSeconds 0 -DurationSeconds 0

Per run: a fresh copy of <scene>\data (the frozen copy is never written; autosaves never move the start),
crowd_density and traffic_density at 0% in its settings.ini (-KeepTraffic: as saved), BOGDY_FRAME_CSV=<run>\frames.csv,
BOGDY_INPUT_SCRIPT=<route>, BOGDY_INPUT_SCRIPT_OUT=<run folder>, the gamepad remaps (VICTORY_PAD_*) cleared so a
recorded pad is not remapped twice, then scene.ini. The game is closed when the route writes `done`, or at
-TimeoutMinutes. Kept per run in <OutDir>\<scene>\: NN-<Label>.log, .frames.csv (in_world=1 only from the first
mark to `done`, rows after `done` dropped, so Comparar measures exactly the route), .marks.csv, .exit.json
(exit 0 when the route ended it, the real code beside it) and the run's raw folder. summary.txt: per segment
average FPS, 1% low, longest frame and hitches.

-Shots also sets BOGDY_CAPTURE (the route's `shot` lines save frames, renamed after the run). A capture folder
changes how command lists are recorded, so a run with -Shots is for pictures, not for numbers.

.EXAMPLE
pwsh -File scripts\ROUTE_TEST.ps1 -Pack D:\rutas -Scene all -Runs 3 -Label B -PlayArgs @('-GameDirectory','D:\Games\Title')
.EXAMPLE
pwsh -File scripts\ROUTE_TEST.ps1 -SelfTest
#>
[CmdletBinding(DefaultParameterSetName = 'Run')]
param(
    [Parameter(Mandatory, ParameterSetName = 'Run')][Parameter(Mandatory, ParameterSetName = 'Record')][Parameter(Mandatory, ParameterSetName = 'Freeze')]
    [string]$Pack,
    [Parameter(Mandatory, ParameterSetName = 'Run')][Parameter(Mandatory, ParameterSetName = 'Record')][Parameter(Mandatory, ParameterSetName = 'Freeze')]
    [string]$Scene,
    [Parameter(ParameterSetName = 'Run')][ValidateRange(1, 20)][int]$Runs = 1,
    [Parameter(ParameterSetName = 'Run')][ValidatePattern('^[A-Za-z0-9]+$')][string]$Label = 'A',
    [Parameter(ParameterSetName = 'Run')][string]$OutDir,
    [Parameter(ParameterSetName = 'Run')][ValidateRange(1, 240)][int]$TimeoutMinutes = 20,
    [Parameter(ParameterSetName = 'Run')][switch]$Shots,
    [Parameter(ParameterSetName = 'Run')][Parameter(ParameterSetName = 'Record')][switch]$KeepTraffic,
    # PLAY_AMD.ps1 to start (default: the one beside this script) and its arguments (-GameDirectory, -Executable...).
    [Parameter(ParameterSetName = 'Run')][Parameter(ParameterSetName = 'Record')][string]$PlayScript = (Join-Path $PSScriptRoot 'PLAY_AMD.ps1'),
    [Parameter(ParameterSetName = 'Run')][Parameter(ParameterSetName = 'Record')][string[]]$PlayArgs = @(),
    # NAME=value lines set for every run (after the defaults, before scene.ini): e.g. the variant's switches.
    [Parameter(ParameterSetName = 'Run')][Parameter(ParameterSetName = 'Record')][string]$EnvFile,
    [Parameter(Mandatory, ParameterSetName = 'Record')][switch]$Record,
    [Parameter(Mandatory, ParameterSetName = 'Freeze')][switch]$Freeze,
    [Parameter(ParameterSetName = 'Freeze')][string]$FromData = (Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'VIctoryBogdy\data'),
    [Parameter(Mandatory, ParameterSetName = 'SelfTest')][switch]$SelfTest
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 3
$inv = [Globalization.CultureInfo]::InvariantCulture

# ------------------------------------------------------------------ pure helpers (self-tested)
function Read-NameValueFile([string]$Path) {
    <# NAME=value lines; '#' or ';' start a comment line. Returns an ordered table. #>
    $out = [ordered]@{}
    if (-not $Path -or -not (Test-Path -LiteralPath $Path -PathType Leaf)) { return $out }
    foreach ($line in Get-Content -LiteralPath $Path) {
        $t = $line.Trim()
        if (-not $t -or $t.StartsWith('#') -or $t.StartsWith(';')) { continue }
        $i = $t.IndexOf('=')
        if ($i -lt 1) { throw "${Path}: not NAME=value: $line" }
        $name = $t.Substring(0, $i).Trim()
        if ($name -notmatch '^[A-Za-z_][A-Za-z0-9_]*$') { throw "${Path}: bad name: $name" }
        $out[$name] = $t.Substring($i + 1).Trim()
    }
    $out
}

function Set-IniValue([string[]]$Lines, [string]$Section, [string]$Key, [string]$Value) {
    <# The settings file with `$Key = $Value` in [$Section] (replaced, or added at the section's end / a new section). #>
    $list = [Collections.Generic.List[string]]::new()
    $in = $false; $done = $false; $seen = $false
    foreach ($l in $Lines) {
        if ($l -match '^\s*\[(.+?)\]\s*$') {
            if ($in -and -not $done) { $list.Add("$Key = $Value"); $done = $true }
            $in = $Matches[1] -eq $Section; if ($in) { $seen = $true }
            $list.Add($l); continue
        }
        if ($in -and -not $done -and $l -match "^\s*$([regex]::Escape($Key))\s*=") { $list.Add("$Key = $Value"); $done = $true; continue }
        $list.Add($l)
    }
    if (-not $done) {
        if (-not $seen) { $list.Add("[$Section]") }
        $list.Add("$Key = $Value")
    }
    , $list.ToArray()
}

function Get-RouteEnd([string[]]$RouteLines) {
    <# The last `w<seconds>` time of a route, and whether it has a `done` step. #>
    $last = 0.0; $hasDone = $false
    foreach ($l in $RouteLines) {
        $t = ($l -split '#', 2)[0].Trim()
        if (-not $t) { continue }
        $w = ($t -split '\s+')
        if ($w[0] -match '^w([0-9.]+)s?$') { $v = [double]::Parse($Matches[1], $inv); if ($v -gt $last) { $last = $v } }
        if ($w[-1] -eq 'done') { $hasDone = $true }
    }
    [pscustomobject]@{ Last = $last; HasDone = $hasDone }
}

function Get-Window([object[]]$Marks) {
    <# From the first mark to the `done` mark (t_us); End = [long]::MaxValue without one. #>
    if (-not $Marks -or $Marks.Count -eq 0) { return $null }
    $start = [long]$Marks[0].t_us
    $doneMark = @($Marks | Where-Object { $_.label -eq 'done' } | Select-Object -First 1)
    $end = if ($doneMark.Count) { [long]$doneMark[0].t_us } else { [long]::MaxValue }
    [pscustomobject]@{ Start = $start; End = $end }
}

function Convert-RouteCsv([string[]]$CsvLines, [object]$Window) {
    <# The engine's frame CSV with in_world=1 only inside the window and the rows after it dropped. #>
    $header = $CsvLines[0]
    $cols = $header.Split(',')
    $ti = [Array]::IndexOf($cols, 't_us'); $wi = [Array]::IndexOf($cols, 'in_world')
    if ($ti -lt 0 -or $wi -lt 0) { throw 'not the engine frame CSV (t_us / in_world missing)' }
    $out = [Collections.Generic.List[string]]::new(); $out.Add($header)
    for ($i = 1; $i -lt $CsvLines.Count; $i++) {
        $l = $CsvLines[$i]; if (-not $l) { continue }
        $f = $l.Split(',')
        $t = [long]$f[$ti]
        if ($t -gt $Window.End) { break }
        $f[$wi] = if ($t -ge $Window.Start) { '1' } else { '0' }
        $out.Add($f -join ',')
    }
    , $out.ToArray()
}

function Get-SegmentStats([object[]]$Rows, [object[]]$Marks) {
    <# Per segment between marks (the last up to `done`): frames, avg fps, 1% low (1000/P99), max ms, hitches/min. #>
    $segs = [Collections.Generic.List[object]]::new()
    $marks = @($Marks | Where-Object { $_.label -ne 'done' })
    $window = Get-Window $Marks
    for ($m = 0; $m -lt $marks.Count; $m++) {
        $from = [long]$marks[$m].t_us
        $to = if ($m + 1 -lt $marks.Count) { [long]$marks[$m + 1].t_us } else { $window.End }
        $ms = [double[]]@($Rows | Where-Object { $_.t -ge $from -and $_.t -lt $to } | ForEach-Object { $_.ms })
        if ($ms.Count -eq 0) { continue }
        $sorted = [double[]]$ms.Clone(); [Array]::Sort($sorted)
        $sum = ($ms | Measure-Object -Sum).Sum
        $p99 = $sorted[[math]::Min($sorted.Count - 1, [math]::Max(0, [math]::Ceiling(0.99 * $sorted.Count) - 1))]
        $min = $sum / 60000.0
        $segs.Add([pscustomobject][ordered]@{
                Segment = $marks[$m].label; Frames = $ms.Count; Seconds = [math]::Round($sum / 1000, 1)
                AvgFps = [math]::Round(1000.0 * $ms.Count / $sum, 2); Low1 = [math]::Round(1000.0 / $p99, 2)
                MaxMs = [math]::Round($sorted[-1], 1)
                H65 = [math]::Round(@($ms | Where-Object { $_ -ge 65 }).Count / $min, 2)
                H100 = [math]::Round(@($ms | Where-Object { $_ -ge 100 }).Count / $min, 2)
            })
    }
    , $segs.ToArray()
}

if ($SelfTest) {
    $fail = 0
    function Assert-That([bool]$c, [string]$what) { if (-not $c) { Write-Host "FAIL: $what" -ForegroundColor Red; $script:fail++ } else { Write-Host "ok: $what" } }
    $ini = Set-IniValue @('; c', '[picture]', 'crowd_density = 100%', 'language = es', '[other]', 'x = 1') 'picture' 'crowd_density' '0%'
    Assert-That ($ini -contains 'crowd_density = 0%' -and -not ($ini -contains 'crowd_density = 100%')) 'ini value replaced in its section'
    $ini = Set-IniValue $ini 'picture' 'traffic_density' '0%'
    Assert-That ([Array]::IndexOf($ini, 'traffic_density = 0%') -lt [Array]::IndexOf($ini, '[other]')) 'ini value added at the end of its section'
    $ini = Set-IniValue @('x = 1') 'picture' 'crowd_density' '0%'
    Assert-That (($ini -join '|') -eq 'x = 1|[picture]|crowd_density = 0%') 'ini section made when missing'
    $end = Get-RouteEnd @('0s until-world a 1500', 'w0 mark world', 'w12.25 stick l 0 1 # go', 'w3 up a')
    Assert-That ($end.Last -eq 12.25 -and -not $end.HasDone) 'route end found, no done'
    Assert-That ((Get-RouteEnd @('w5 done')).HasDone) 'done found'
    $marks = @([pscustomobject]@{ t_us = 100; label = 'world' }, [pscustomobject]@{ t_us = 300; label = 'drive' }, [pscustomobject]@{ t_us = 500; label = 'done' })
    $csv = Convert-RouteCsv @('frame,t_us,frame_ms,fg,in_world', '0,50,10,0,1', '1,150,10,0,0', '2,450,10,0,0', '3,600,10,0,1') (Get-Window $marks)
    Assert-That (($csv -join '|') -eq 'frame,t_us,frame_ms,fg,in_world|0,50,10,0,0|1,150,10,0,1|2,450,10,0,1') 'CSV window from the first mark to done'
    $rows = @(1..200 | ForEach-Object { [pscustomobject]@{ t = 100 + $_; ms = 20.0 } }) + @([pscustomobject]@{ t = 350; ms = 120.0 })
    $s = Get-SegmentStats $rows $marks
    Assert-That ($s.Count -eq 2 -and $s[0].Segment -eq 'world' -and $s[0].AvgFps -eq 50 -and $s[1].MaxMs -eq 120) 'segments split at the marks'
    $tmp = Join-Path ([IO.Path]::GetTempPath()) ("route-selftest-" + [guid]::NewGuid().ToString('N') + '.ini')
    Set-Content -LiteralPath $tmp -Value @('# c', 'BOGDY_X=1', 'VICTORY_Y = a b') -Encoding utf8
    $nv = Read-NameValueFile $tmp; Remove-Item -LiteralPath $tmp
    Assert-That ($nv['BOGDY_X'] -eq '1' -and $nv['VICTORY_Y'] -eq 'a b') 'NAME=value file read'
    if ($fail) { Write-Host "$fail failed" -ForegroundColor Red; exit 1 }
    Write-Host 'ROUTE_TEST self-test: all ok'; exit 0
}

# ------------------------------------------------------------------ scenes
if (-not (Test-Path -LiteralPath $Pack -PathType Container)) {
    if ($Freeze) { New-Item -ItemType Directory -Force -Path $Pack | Out-Null } else { throw "No scene pack folder: $Pack" }
}
$Pack = (Get-Item -LiteralPath $Pack).FullName
$scenes = if ($Scene -eq 'all') {
    @(Get-ChildItem -LiteralPath $Pack -Directory | Where-Object { Test-Path -LiteralPath (Join-Path $_.FullName 'route.txt') } | ForEach-Object Name)
} else { @($Scene) }
if ($scenes.Count -eq 0) { throw "No scene with a route.txt in $Pack" }
foreach ($s in $scenes) { if ($s -notmatch '^[A-Za-z0-9._-]+$') { throw "Bad scene name: $s" } }

if ($Freeze) {
    if ($scenes.Count -ne 1) { throw '-Freeze makes one scene at a time' }
    if (-not (Test-Path -LiteralPath $FromData -PathType Container)) { throw "No data folder to freeze: $FromData" }
    foreach ($running in 'victory-amd', 'game_scarlett_master') { if (Get-Process $running -ErrorAction SilentlyContinue) { throw 'Close the game first (its data folder must not change while it is copied).' } }
    $dest = Join-Path $Pack "$($scenes[0])\data"
    if (Test-Path -LiteralPath $dest) { Remove-Item -LiteralPath $dest -Recurse -Force }
    New-Item -ItemType Directory -Force -Path (Split-Path $dest) | Out-Null
    Copy-Item -LiteralPath $FromData -Destination $dest -Recurse
    $n = @(Get-ChildItem -LiteralPath $dest -Recurse -File).Count
    Write-Host "Scene $($scenes[0]): $n files of $FromData frozen in $dest. Next: -Record (or write route.txt by hand)."
    exit 0
}

if (-not (Test-Path -LiteralPath $PlayScript -PathType Leaf)) { throw "PLAY_AMD.ps1 not found: $PlayScript (-PlayScript)" }
$pwsh = (Get-Process -Id $PID).Path

function Initialize-RunData([string]$SceneDir, [string]$To) {
    $from = Join-Path $SceneDir 'data'
    if (-not (Test-Path -LiteralPath $from -PathType Container)) { throw "Scene without data\ (make it with -Freeze): $SceneDir" }
    if (Test-Path -LiteralPath $To) { Remove-Item -LiteralPath $To -Recurse -Force }
    Copy-Item -LiteralPath $from -Destination $To -Recurse
    if (-not $KeepTraffic) {
        $inis = @(Get-ChildItem -LiteralPath $To -Recurse -Filter 'settings.ini' -File)
        if ($inis.Count -eq 0) { Write-Warning "No settings.ini in the scene's data: crowds and traffic stay as the game's default" }
        foreach ($ini in $inis) {
            $lines = @(Get-Content -LiteralPath $ini.FullName)
            foreach ($k in 'crowd_density', 'traffic_density') { $lines = Set-IniValue $lines 'picture' $k '0%' }
            Set-Content -LiteralPath $ini.FullName -Value $lines -Encoding utf8
        }
    }
}

function Set-RunEnvironment([hashtable]$Values) {
    foreach ($k in $Values.Keys) { Set-Item -Path "env:$k" -Value $Values[$k] }
}

function Stop-Game {
    foreach ($name in 'victory-amd', 'game_scarlett_master') {
        Get-Process $name -ErrorAction SilentlyContinue | ForEach-Object { try { $_.Kill($true) } catch { } }
    }
}

# Remaps would apply twice to a recorded pad: off for recording and replaying.
foreach ($v in @(Get-ChildItem env: | Where-Object Name -like 'VICTORY_PAD_*')) { Remove-Item -LiteralPath "env:$($v.Name)" }
$extra = Read-NameValueFile $EnvFile

if ($Record) {
    if ($scenes.Count -ne 1) { throw '-Record records one scene at a time' }
    $sceneDir = Join-Path $Pack $scenes[0]
    $route = Join-Path $sceneDir 'route.txt'
    if (Test-Path -LiteralPath $route) { Copy-Item -LiteralPath $route -Destination "$route.bak" -Force; Write-Host "Old route kept as route.txt.bak" }
    $work = Join-Path $Pack "_record-$($scenes[0])"
    Initialize-RunData $sceneDir (Join-Path $work 'data')
    New-Item -ItemType Directory -Force -Path (Join-Path $work 'logs') | Out-Null
    foreach ($k in 'BOGDY_INPUT_SCRIPT', 'BOGDY_INPUT_SCRIPT_OUT') { Remove-Item -LiteralPath "env:$k" -ErrorAction SilentlyContinue }
    Set-RunEnvironment $extra
    Set-RunEnvironment (Read-NameValueFile (Join-Path $sceneDir 'scene.ini'))
    $env:BOGDY_INPUT_RECORD = $route
    Write-Host "Recording $($scenes[0]): press A at the start screen, play the route, then close the game."
    $p = Start-Process -FilePath $pwsh -ArgumentList (@('-NoProfile', '-File', $PlayScript, '-DataDirectory', (Join-Path $work 'data'), '-LogDirectory', (Join-Path $work 'logs')) + $PlayArgs) -NoNewWindow -PassThru -Wait
    Remove-Item env:BOGDY_INPUT_RECORD
    if (-not (Test-Path -LiteralPath $route)) { throw "Nothing recorded (no $route); see the log in $work\logs" }
    $lines = @(Get-Content -LiteralPath $route)
    $end = Get-RouteEnd $lines
    if (-not $end.HasDone) { Add-Content -LiteralPath $route -Value ("w{0} done" -f ($end.Last + 2).ToString('0.###', $inv)) }
    Write-Host ("Route recorded: {0} lines, {1:N1} s of play (exit {2}). Add 'w<seconds> mark <label>' lines to split it: {3}" -f $lines.Count, $end.Last, $p.ExitCode, $route)
    Remove-Item -LiteralPath (Join-Path $work 'data') -Recurse -Force -ErrorAction SilentlyContinue
    exit 0
}

# ------------------------------------------------------------------ runs
if (-not $OutDir) { $OutDir = Join-Path $Pack ("results\{0}-{1}" -f (Get-Date -Format 'yyyyMMdd-HHmmss'), $Label) }
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
$summary = [Collections.Generic.List[string]]::new()
$summary.Add("ROUTE_TEST $(Get-Date -Format 'yyyy-MM-dd HH:mm') label=$Label runs=$Runs traffic=$(if ($KeepTraffic) { 'as saved' } else { '0%' }) shots=$([bool]$Shots)")
foreach ($sc in $scenes) {
    $sceneDir = Join-Path $Pack $sc
    $route = Join-Path $sceneDir 'route.txt'
    if (-not (Test-Path -LiteralPath $route -PathType Leaf)) { throw "Scene without route.txt: $sceneDir" }
    $sceneOut = Join-Path $OutDir $sc
    New-Item -ItemType Directory -Force -Path $sceneOut | Out-Null
    $sceneEnv = Read-NameValueFile (Join-Path $sceneDir 'scene.ini')
    for ($r = 1; $r -le $Runs; $r++) {
        $nn = '{0:D2}' -f ((@(Get-ChildItem -LiteralPath $sceneOut -Filter '*.log' -File).Count) + 1)
        $runDir = Join-Path $sceneOut "$nn-$Label.run"
        New-Item -ItemType Directory -Force -Path $runDir | Out-Null
        $data = Join-Path $Pack '_run\data'
        Initialize-RunData $sceneDir $data
        Remove-Item -LiteralPath (Join-Path $runDir 'done') -ErrorAction SilentlyContinue
        Remove-Item env:BOGDY_INPUT_RECORD -ErrorAction SilentlyContinue
        Remove-Item env:BOGDY_CAPTURE -ErrorAction SilentlyContinue
        # An explicit path: without BOGDY_LOG_FILE, `1` would put the CSV in %TEMP%. The marks go beside it.
        $csvPath = Join-Path $runDir 'frames.csv'
        $marksPath = Join-Path $runDir 'frames.marks.csv'
        Remove-Item -LiteralPath $csvPath, $marksPath -ErrorAction SilentlyContinue
        $env:BOGDY_FRAME_CSV = $csvPath
        $env:BOGDY_INPUT_SCRIPT = $route
        $env:BOGDY_INPUT_SCRIPT_OUT = $runDir
        if ($Shots) { $env:BOGDY_CAPTURE = (Join-Path $runDir 'shots') ; New-Item -ItemType Directory -Force -Path $env:BOGDY_CAPTURE | Out-Null }
        Set-RunEnvironment $extra
        Set-RunEnvironment $sceneEnv
        Write-Host "[$sc $r/$Runs] start ($Label); the game closes itself when the route is done (limit $TimeoutMinutes min)"
        $p = Start-Process -FilePath $pwsh -ArgumentList (@('-NoProfile', '-File', $PlayScript, '-DataDirectory', $data, '-LogDirectory', $runDir) + $PlayArgs) -NoNewWindow -PassThru
        $deadline = (Get-Date).AddMinutes($TimeoutMinutes)
        $ended = 'process'
        while (-not $p.HasExited) {
            if (Test-Path -LiteralPath (Join-Path $runDir 'done')) { $ended = 'route-done'; break }
            if ((Get-Date) -gt $deadline) { $ended = 'timeout'; break }
            Start-Sleep -Seconds 2
        }
        if ($ended -ne 'process') {
            # The CSV's writer sends its rows about once a second: let the last ones reach the file.
            if ($ended -eq 'route-done') { Start-Sleep -Seconds 3 }
            Stop-Game
            if (-not $p.WaitForExit(60000)) { try { $p.Kill($true) } catch { } }
        }
        $log = Get-ChildItem -LiteralPath $runDir -Filter '*-runtime.log' -File | Sort-Object LastWriteTime -Descending | Select-Object -First 1
        if (-not $log) { Write-Warning "[$sc $r] no engine log in $runDir"; continue }
        $base = Join-Path $sceneOut "$nn-$Label"
        Copy-Item -LiteralPath $log.FullName -Destination "$base.log" -Force
        $exitFile = "$($log.FullName).exit.json"
        $exit = if (Test-Path -LiteralPath $exitFile) { Get-Content -LiteralPath $exitFile -Raw | ConvertFrom-Json } else { $null }
        $real = if ($exit) { $exit.ExitCode } else { $null }
        [ordered]@{
            ExitCode = $(if ($ended -eq 'route-done') { 0 } else { $real }); RealExitCode = $real; EndedBy = $ended
            Note = 'ROUTE_TEST.ps1: exit 0 when the route wrote done and the runner closed the game.'
        } | ConvertTo-Json | Set-Content -LiteralPath "$base.exit.json" -Encoding utf8
        $line ="$sc $nn-${Label}: ended by $ended (exit $real)"
        if ((Test-Path -LiteralPath $csvPath) -and (Test-Path -LiteralPath $marksPath)) {
            $marks = @(Import-Csv -LiteralPath $marksPath)
            Copy-Item -LiteralPath $marksPath -Destination "$base.marks.csv" -Force
            $window = Get-Window $marks
            $csvLines = [IO.File]::ReadAllLines($csvPath)
            [IO.File]::WriteAllLines("$base.frames.csv", (Convert-RouteCsv $csvLines $window))
            $rows = foreach ($row in (Import-Csv -LiteralPath $csvPath)) { [pscustomobject]@{ t = [long]$row.t_us; ms = [double]::Parse($row.frame_ms, $inv) } }
            $segs = Get-SegmentStats @($rows) $marks
            $line += "`n" + (($segs | Format-Table -AutoSize | Out-String).TrimEnd())
            if ($ended -ne 'route-done') { $line += "`n  (no done: the window runs to the end of the CSV; not comparable)" }
        } else {
            $line += ' - no frame CSV or no marks (the route needs `mark` lines; BOGDY_FRAME_CSV=1 is set by this script)'
            if (Test-Path -LiteralPath $csvPath) { Copy-Item -LiteralPath $csvPath -Destination "$base.frames.csv" -Force }
        }
        if ($Shots) {
            $shotDir = Join-Path $runDir 'shots'; $list = Join-Path $shotDir 'shots.txt'
            if (Test-Path -LiteralPath $list) {
                foreach ($s in Get-Content -LiteralPath $list) {
                    $parts = $s -split ' ', 2
                    $png = Join-Path $shotDir $parts[0]
                    if ($parts.Count -eq 2 -and (Test-Path -LiteralPath $png)) { Move-Item -LiteralPath $png -Destination (Join-Path $shotDir "$($parts[1]).png") -Force }
                }
            }
            $line += "`n  (-Shots: pictures in $shotDir; these numbers are not for comparing)"
        }
        Write-Host $line
        $summary.Add($line)
        Remove-Item -LiteralPath $data -Recurse -Force -ErrorAction SilentlyContinue
    }
    $summary.Add("Compare: pwsh -File Comparar-V28.ps1 -LogsDir `"$sceneOut`" -SkipSeconds 0 -DurationSeconds 0")
}
Set-Content -LiteralPath (Join-Path $OutDir 'summary.txt') -Value $summary -Encoding utf8
Write-Host "Results: $OutDir (summary.txt)"
