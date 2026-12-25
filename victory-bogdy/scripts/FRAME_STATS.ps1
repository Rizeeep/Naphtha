<#
.SYNOPSIS
Frame time statistics from the engine's per-frame CSV (BOGDY_FRAME_CSV) or a PresentMon CSV.

.DESCRIPTION
For each run: average FPS, lowest frame FPS, 1 % and 0.1 % lows, P50/P95/P99/P99.9 frame time,
hitches of 65 ms or more and of 100 ms or more per minute, and the longest frame. With -Group the runs
are summed up per group (median and range), and with two groups each metric gets a verdict by the
noise rule of docs/v2.7/BENCHMARK_RESULTS.md: the second group wins if its median is better than the
first group's by more than the first group's range, loses if worse by more, and ties otherwise.

Lows, as named here:
- "1% low (avg)": FPS of the mean frame time of the slowest 1 % of frames (1000 / mean ms).
- "1% low (pct)": 1000 / the 99th percentile of frame time.
Both are given; they are not the same number.

Percentiles are nearest-rank on the sorted frame times (index ceil(p * n) - 1).

Engine CSV columns used: t_us, frame_ms, in_world (and fg for the share of frames through frame
generation). PresentMon: MsBetweenPresents (or FrameTime / msBetweenPresents), with TimeInSeconds or
CPUStartTime for the time axis; -Process keeps the rows of one application.

.EXAMPLE
pwsh -File scripts\FRAME_STATS.ps1 -LiteralPath run1.frames.csv,run2.frames.csv -FromWorld -SkipSeconds 180

.EXAMPLE
pwsh -File scripts\FRAME_STATS.ps1 -LiteralPath a1.csv,a2.csv,a3.csv,b1.csv,b2.csv,b3.csv -Group A,A,A,B,B,B -SkipSeconds 180 -DurationSeconds 360

.EXAMPLE
pwsh -File scripts\FRAME_STATS.ps1 -SelfTest
#>
[CmdletBinding(DefaultParameterSetName = 'Runs')]
param(
    [Parameter(Mandatory, ParameterSetName = 'Runs')][string[]]$LiteralPath,
    # One label per file (default: the file name).
    [Parameter(ParameterSetName = 'Runs')][string[]]$Label,
    # One group per file (e.g. V2.6,V2.6,V2.6,V2.7,V2.7,V2.7): median and range per group.
    [Parameter(ParameterSetName = 'Runs')][string[]]$Group,
    # Seconds left out at the start (from the first row, or from world entry with -FromWorld).
    [Parameter(ParameterSetName = 'Runs')][double]$SkipSeconds = 0,
    # Seconds measured after the skip (0: to the end).
    [Parameter(ParameterSetName = 'Runs')][double]$DurationSeconds = 0,
    # Engine CSV: count from the first row with in_world=1.
    [Parameter(ParameterSetName = 'Runs')][switch]$FromWorld,
    # PresentMon CSV: only rows whose Application/ProcessName is this.
    [Parameter(ParameterSetName = 'Runs')][string]$Process,
    # Also write the results as JSON here.
    [Parameter(ParameterSetName = 'Runs')][string]$Json,
    # Return the result objects instead of printing tables.
    [Parameter(ParameterSetName = 'Runs')][switch]$PassThru,
    # Run the built-in test on small synthetic CSVs and exit 0/1.
    [Parameter(Mandatory, ParameterSetName = 'SelfTest')][switch]$SelfTest
)
Set-StrictMode -Version 3
$ErrorActionPreference = 'Stop'
$inv = [Globalization.CultureInfo]::InvariantCulture

function Get-FrameColumn {
    param([string[]]$Names)
    foreach ($candidate in 'frame_ms', 'MsBetweenPresents', 'msBetweenPresents', 'FrameTime', 'frametime', 'ms') {
        if ($Names -contains $candidate) { return $candidate }
    }
    return $null
}

function Read-FrameRun {
    <# The frame times (ms) and their end times (s) of one CSV, after the skip and duration window. #>
    param([string]$Path, [double]$Skip, [double]$Duration, [bool]$World, [string]$App)
    $full = (Get-Item -LiteralPath $Path).FullName
    $rows = @(Import-Csv -LiteralPath $full)
    if ($rows.Count -eq 0) { throw "No rows in $Path" }
    $names = @($rows[0].PSObject.Properties.Name)
    $frameColumn = Get-FrameColumn $names
    if (-not $frameColumn) { throw "No frame time column (frame_ms, MsBetweenPresents, FrameTime) in $Path" }
    $engine = $names -contains 't_us'
    if ($App) {
        $appColumn = @('Application', 'ProcessName') | Where-Object { $names -contains $_ } | Select-Object -First 1
        if (-not $appColumn) { throw "-Process given but $Path has no Application/ProcessName column" }
        $rows = @($rows | Where-Object { $_.$appColumn -eq $App })
    }
    $times = [Collections.Generic.List[double]]::new()
    $frames = [Collections.Generic.List[double]]::new()
    $fgFlags = [Collections.Generic.List[bool]]::new()
    $worldAt = $null
    $clock = 0.0
    $first = $true
    foreach ($row in $rows) {
        $ms = 0.0
        if (-not [double]::TryParse($row.$frameColumn, [Globalization.NumberStyles]::Float, $inv, [ref]$ms)) { continue }
        if ($engine) {
            $t = [double]::Parse($row.t_us, $inv) / 1e6
        } elseif ($names -contains 'TimeInSeconds') {
            $t = [double]::Parse($row.TimeInSeconds, $inv)
        } elseif ($names -contains 'CPUStartTime') {
            $t = [double]::Parse($row.CPUStartTime, $inv) / 1e3
        } else {
            $clock += $ms / 1e3
            $t = $clock
        }
        # The engine's first row has no frame before it.
        if ($first -and $engine) { $first = $false; if ($ms -le 0) { continue } }
        $first = $false
        if ($World -and $null -eq $worldAt) {
            if (-not $engine) { throw "-FromWorld needs the engine CSV (in_world column): $Path" }
            if ($row.in_world -ne '1') { continue }
            $worldAt = $t
        }
        $times.Add($t)
        $frames.Add($ms)
        $fgFlags.Add($engine -and $names -contains 'fg' -and $row.fg -eq '1')
    }
    if ($World -and $null -eq $worldAt) { throw "No row with in_world=1 in $Path" }
    if ($times.Count -eq 0) { throw "No frames in $Path" }
    $from = $(if ($World) { $worldAt } else { $times[0] }) + $Skip
    $to = if ($Duration -gt 0) { $from + $Duration } else { [double]::MaxValue }
    $kept = [Collections.Generic.List[double]]::new()
    $keptFg = 0
    for ($i = 0; $i -lt $times.Count; $i++) {
        if ($times[$i] -ge $from -and $times[$i] -le $to) {
            $kept.Add($frames[$i])
            if ($fgFlags[$i]) { $keptFg++ }
        }
    }
    if ($kept.Count -eq 0) { throw "No frames left in $Path after skipping $Skip s" }
    [pscustomobject]@{
        Frames  = $kept.ToArray()
        Source  = $(if ($engine) { 'engine' } else { 'presentmon' })
        FgShare = $(if ($engine) { $keptFg / $kept.Count } else { $null })
    }
}

function Get-Percentile {
    param([double[]]$Sorted, [double]$P)
    $index = [math]::Max(0, [math]::Ceiling($P * $Sorted.Count) - 1)
    return $Sorted[[math]::Min($index, $Sorted.Count - 1)]
}

function Get-WorstMeanFps {
    <# FPS of the mean of the slowest share of frames (at least one frame). #>
    param([double[]]$Sorted, [double]$Share)
    $n = [math]::Max(1, [int][math]::Floor($Sorted.Count * $Share))
    $sum = 0.0
    for ($i = $Sorted.Count - $n; $i -lt $Sorted.Count; $i++) { $sum += $Sorted[$i] }
    return 1000.0 / ($sum / $n)
}

function Get-FrameStats {
    param([string]$Name, [double[]]$Frames, [object]$FgShare, [string]$Source)
    $sorted = [double[]]$Frames.Clone()
    [Array]::Sort($sorted)
    $total = 0.0
    foreach ($ms in $Frames) { $total += $ms }
    $minutes = $total / 60000.0
    $over65 = @($Frames | Where-Object { $_ -ge 65 }).Count
    $over100 = @($Frames | Where-Object { $_ -ge 100 }).Count
    [pscustomobject][ordered]@{
        Run           = $Name
        Source        = $Source
        Frames        = $Frames.Count
        Minutes       = [math]::Round($minutes, 2)
        AvgFps        = [math]::Round(1000.0 * $Frames.Count / $total, 2)
        MinFps        = [math]::Round(1000.0 / $sorted[-1], 2)
        Low1Avg       = [math]::Round((Get-WorstMeanFps $sorted 0.01), 2)
        Low01Avg      = [math]::Round((Get-WorstMeanFps $sorted 0.001), 2)
        Low1Pct       = [math]::Round(1000.0 / (Get-Percentile $sorted 0.99), 2)
        Low01Pct      = [math]::Round(1000.0 / (Get-Percentile $sorted 0.999), 2)
        AvgMs         = [math]::Round($total / $Frames.Count, 3)
        P50Ms         = [math]::Round((Get-Percentile $sorted 0.50), 3)
        P95Ms         = [math]::Round((Get-Percentile $sorted 0.95), 3)
        P99Ms         = [math]::Round((Get-Percentile $sorted 0.99), 3)
        P999Ms        = [math]::Round((Get-Percentile $sorted 0.999), 3)
        MaxMs         = [math]::Round($sorted[-1], 3)
        Hitch65PerMin = [math]::Round($over65 / $minutes, 2)
        Hitch100PerMin = [math]::Round($over100 / $minutes, 2)
        FgShare       = $(if ($null -ne $FgShare) { [math]::Round($FgShare, 3) } else { $null })
    }
}

# Metric, and whether a higher value is better (for the verdict).
$Metrics = [ordered]@{
    AvgFps = $true; MinFps = $true; Low1Avg = $true; Low01Avg = $true; Low1Pct = $true; Low01Pct = $true
    AvgMs = $false; P50Ms = $false; P95Ms = $false; P99Ms = $false; P999Ms = $false; MaxMs = $false
    Hitch65PerMin = $false; Hitch100PerMin = $false
}

function Get-Median {
    param([double[]]$Values)
    $s = [double[]]$Values.Clone()
    [Array]::Sort($s)
    $m = [int][math]::Floor($s.Count / 2)
    if ($s.Count % 2) { return $s[$m] }
    return ($s[$m - 1] + $s[$m]) / 2
}

function Get-GroupSummary {
    <# Median, range and verdict (with exactly two groups, the second against the first) per metric. #>
    param([object[]]$Runs, [string[]]$Groups)
    $names = @($Groups | Select-Object -Unique)
    $summary = foreach ($metric in $Metrics.Keys) {
        $row = [ordered]@{ Metric = $metric }
        $stats = @{}
        foreach ($g in $names) {
            $values = [double[]]@(for ($i = 0; $i -lt $Runs.Count; $i++) { if ($Groups[$i] -eq $g) { $Runs[$i].$metric } })
            $median = Get-Median $values
            $range = ($values | Measure-Object -Maximum).Maximum - ($values | Measure-Object -Minimum).Minimum
            $stats[$g] = @{ Median = $median; Range = $range; N = $values.Count }
            $row["$g median"] = [math]::Round($median, 2)
            $row["$g range"] = [math]::Round($range, 2)
        }
        if ($names.Count -eq 2) {
            $base = $stats[$names[0]]
            $delta = $stats[$names[1]].Median - $base.Median
            if (-not $Metrics[$metric]) { $delta = -$delta }
            $row['Verdict'] = if ($base.N -lt 2) { 'n/a (1 base run)' } elseif ($delta -gt $base.Range) { 'wins' } elseif (-$delta -gt $base.Range) { 'loses' } else { 'ties' }
        }
        [pscustomobject]$row
    }
    return $summary
}

function Invoke-FrameStats {
    param([string[]]$Paths, [string[]]$Labels, [string[]]$Groups, [double]$Skip, [double]$Duration, [bool]$World, [string]$App)
    if ($Labels -and $Labels.Count -ne $Paths.Count) { throw '-Label needs one label per file' }
    if ($Groups -and $Groups.Count -ne $Paths.Count) { throw '-Group needs one group per file' }
    $runs = for ($i = 0; $i -lt $Paths.Count; $i++) {
        $name = if ($Labels) { $Labels[$i] } else { [IO.Path]::GetFileName($Paths[$i]) }
        $read = Read-FrameRun -Path $Paths[$i] -Skip $Skip -Duration $Duration -World $World -App $App
        Get-FrameStats -Name $name -Frames $read.Frames -FgShare $read.FgShare -Source $read.Source
    }
    $runs = @($runs)
    # (Not `$groups`: names are case-blind and `$Groups` is a [string[]] parameter.)
    $summary = if ($Groups) { @(Get-GroupSummary -Runs $runs -Groups $Groups) } else { @() }
    [pscustomobject]@{ Runs = $runs; Groups = $summary; SkipSeconds = $Skip; DurationSeconds = $Duration; FromWorld = $World }
}

function ConvertTo-MarkdownTable {
    param([object[]]$Rows)
    if (-not $Rows) { return '' }
    $cols = @($Rows[0].PSObject.Properties.Name)
    $lines = @(('| ' + ($cols -join ' | ') + ' |'), ('|' + (($cols | ForEach-Object { '---' }) -join '|') + '|'))
    foreach ($r in $Rows) {
        $cells = foreach ($c in $cols) { $v = $r.$c; if ($v -is [double]) { $v.ToString($inv) } else { "$v" } }
        $lines += '| ' + ($cells -join ' | ') + ' |'
    }
    return $lines -join [Environment]::NewLine
}

function Invoke-SelfTest {
    $dir = Join-Path ([IO.Path]::GetTempPath()) ("frame-stats-test-" + [guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Path $dir | Out-Null
    $failures = [Collections.Generic.List[string]]::new()
    function Assert-Equal($Name, $Expected, $Actual) {
        if ([math]::Abs([double]$Expected - [double]$Actual) -gt 1e-6) { $failures.Add("$Name expected $Expected, got $Actual") }
    }
    try {
        # Engine CSV: a first row (no frame before it), 10 menu frames, then 1000 world frames of
        # 20 ms of which 10 are 100 ms (the slowest 1 %) and the very last one 250 ms.
        $header = 'frame,t_us,frame_ms,fg,in_world,present_ms,dlssfg_ms'
        $lines = [Collections.Generic.List[string]]::new()
        $lines.Add($header)
        $t = 0
        $lines.Add("0,0,0.000,0,0,0.000,0.000")
        $n = 1
        for ($i = 0; $i -lt 10; $i++) { $t += 50000; $lines.Add("$n,$t,50.000,0,0,0.100,0.000"); $n++ }
        for ($i = 0; $i -lt 1000; $i++) {
            $ms = if ($i -eq 999) { 250 } elseif ($i % 100 -eq 50) { 100 } else { 20 }
            $t += $ms * 1000
            $fg = [int]($i % 2 -eq 0)
            $lines.Add("$n,$t,$($ms.ToString('0.000', $inv)),$fg,1,0.100,0.000"); $n++
        }
        $engine = Join-Path $dir 'engine.frames.csv'
        [IO.File]::WriteAllLines($engine, $lines)
        $r = (Invoke-FrameStats -Paths @($engine) -Skip 0 -Duration 0 -World $true).Runs[0]
        # 989 x 20 + 10 x 100 + 250 = 21 030 ms over 1000 frames.
        Assert-Equal 'frames' 1000 $r.Frames
        Assert-Equal 'avg fps' 47.55 $r.AvgFps
        Assert-Equal 'avg ms' 21.03 $r.AvgMs
        Assert-Equal 'min fps' 4 $r.MinFps
        Assert-Equal 'p50' 20 $r.P50Ms
        Assert-Equal 'p95' 20 $r.P95Ms
        # Sorted: 989 x 20, 10 x 100, 250: the 990th (index 989) is the first 100.
        Assert-Equal 'p99' 100 $r.P99Ms
        Assert-Equal 'p99.9' 100 $r.P999Ms
        Assert-Equal 'max' 250 $r.MaxMs
        # Slowest 10 frames: 9 x 100 + 250 = 1150 ms, mean 115 ms.
        Assert-Equal '1% low avg' 8.7 $r.Low1Avg
        Assert-Equal '0.1% low avg' 4 $r.Low01Avg
        Assert-Equal '1% low pct' 10 $r.Low1Pct
        # 11 hitches of 65 ms or more and of 100 ms or more in 21.03 s (0.3505 min).
        Assert-Equal 'hitch65/min' 31.38 $r.Hitch65PerMin
        Assert-Equal 'hitch100/min' 31.38 $r.Hitch100PerMin
        # The menu's frames are left out with -FromWorld and kept without it.
        $all = (Invoke-FrameStats -Paths @($engine) -Skip 0 -Duration 0 -World $false).Runs[0]
        Assert-Equal 'frames without -FromWorld' 1010 $all.Frames
        # World entry at the first world frame's end (0.52 s); skipping 2.01 s keeps frames ending at
        # 2.53 s or later: world frame 97 (2.54 s) to 999, 903 frames.
        $skipped = (Invoke-FrameStats -Paths @($engine) -Skip 2.01 -Duration 0 -World $true).Runs[0]
        Assert-Equal 'frames after a 2.01 s skip' 903 $skipped.Frames
        # And a 1 s window after that skip: frames ending from 2.53 s to 3.53 s (97 to 146), 50 frames.
        $window = (Invoke-FrameStats -Paths @($engine) -Skip 2.01 -Duration 1 -World $true).Runs[0]
        Assert-Equal 'frames in a 1 s window' 50 $window.Frames

        # PresentMon CSV: 600 frames of 16 ms, then 400 of 33 ms, for one process among two.
        $pm = [Collections.Generic.List[string]]::new()
        $pm.Add('Application,ProcessID,TimeInSeconds,MsBetweenPresents,MsBetweenDisplayChange')
        $time = 0.0
        for ($i = 0; $i -lt 1000; $i++) {
            $ms = if ($i -lt 600) { 16 } else { 33 }
            $time += $ms / 1000
            $pm.Add("game.exe,1,$($time.ToString('0.000000', $inv)),$ms,$ms")
            $pm.Add("other.exe,2,$($time.ToString('0.000000', $inv)),1,1")
        }
        $presentmon = Join-Path $dir 'presentmon.csv'
        [IO.File]::WriteAllLines($presentmon, $pm)
        $p = (Invoke-FrameStats -Paths @($presentmon) -Skip 0 -Duration 0 -World $false -App 'game.exe').Runs[0]
        Assert-Equal 'pm frames' 1000 $p.Frames
        Assert-Equal 'pm p50' 16 $p.P50Ms
        Assert-Equal 'pm p95' 33 $p.P95Ms
        Assert-Equal 'pm hitch65' 0 $p.Hitch65PerMin

        # Groups: three runs each, the second group clearly faster on average FPS.
        $groupFiles = foreach ($spec in @(@('a1', 20.0), @('a2', 20.4), @('a3', 19.8), @('b1', 16.0), @('b2', 16.2), @('b3', 15.9))) {
            $file = Join-Path $dir "$($spec[0]).csv"
            $g = [Collections.Generic.List[string]]::new()
            $g.Add('frame,t_us,frame_ms,fg,in_world')
            $tt = 0
            for ($i = 0; $i -lt 200; $i++) { $tt += [int]($spec[1] * 1000); $g.Add("$i,$tt,$($spec[1].ToString('0.000', $inv)),0,1") }
            [IO.File]::WriteAllLines($file, $g)
            $file
        }
        $res = Invoke-FrameStats -Paths @($groupFiles) -Groups @('A', 'A', 'A', 'B', 'B', 'B') -Skip 0 -Duration 0 -World $false
        $fps = $res.Groups | Where-Object Metric -eq 'AvgFps'
        Assert-Equal 'group A median fps' 50 $fps.'A median'
        if ($fps.Verdict -ne 'wins') { $failures.Add("AvgFps verdict expected wins, got $($fps.Verdict)") }
        $p50 = $res.Groups | Where-Object Metric -eq 'P50Ms'
        if ($p50.Verdict -ne 'wins') { $failures.Add("P50Ms verdict expected wins, got $($p50.Verdict)") }
        $hitch = $res.Groups | Where-Object Metric -eq 'Hitch65PerMin'
        if ($hitch.Verdict -ne 'ties') { $failures.Add("Hitch65PerMin verdict expected ties, got $($hitch.Verdict)") }
    } finally {
        Remove-Item -LiteralPath $dir -Recurse -Force -ErrorAction SilentlyContinue
    }
    if ($failures.Count) {
        $failures | ForEach-Object { Write-Host "FAIL $_" }
        return 1
    }
    Write-Host 'FRAME_STATS self-test: all checks passed'
    return 0
}

if ($SelfTest) { exit (Invoke-SelfTest) }

$result = Invoke-FrameStats -Paths $LiteralPath -Labels $Label -Groups $Group -Skip $SkipSeconds -Duration $DurationSeconds -World $FromWorld.IsPresent -App $Process
if ($Json) {
    $result | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath $Json -Encoding utf8
}
if ($PassThru) { return $result }
Write-Output '## Runs'
Write-Output ''
Write-Output (ConvertTo-MarkdownTable $result.Runs)
if ($result.Groups.Count) {
    Write-Output ''
    Write-Output '## Groups (median and range; verdict: second group against the first, noise = first group''s range)'
    Write-Output ''
    Write-Output (ConvertTo-MarkdownTable $result.Groups)
}
