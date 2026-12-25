# Compare the same route with BOGDY_THIN_LARGEST_FIRST=0 and 1, leaving all other options unchanged.
# Compare FSR 2x runs. Callback intervals are internal measurements.
# Keep startup separate from samples after the first ten seconds of FG.
[CmdletBinding()]
param([Parameter(Mandatory)][string[]]$Log)
$ErrorActionPreference='Stop'
foreach ($path in $Log) {
    $start=$null
    $initial=0
    $later=0
    $peaks=@()
    $fps=@()
    $p99=@()
    $priority=$null
    foreach ($line in [IO.File]::ReadLines((Get-Item -LiteralPath $path).FullName)) {
        if ($line -match 'deferred lists: .*largest_first=(true|false)') { $priority=$Matches[1] }
        if ($line -notmatch '^(\S+Z) .*?(FSR frame generation: context made|hitch: frame interval|frame generation shown:)') {continue}
        $time=[datetimeoffset]::Parse($Matches[1])
        if ($line.Contains('context made') -and !$start) { $start=$time }
        $warm=$start -and ($time-$start).TotalSeconds -ge 10
        if ($line.Contains('hitch: frame interval')) {
            if ($warm) { $later++ } else { $initial++ }
        }
        # The shown window covers approximately five seconds before its timestamp.
        if ($warm -and ($time-$start).TotalSeconds -ge 15 -and
            $line -match 'shown: ([\d.]+) pictures/s .*99th ([\d.]+), longest ([\d.]+)') {
            $fps+=[double]$Matches[1]
            $p99+=[double]$Matches[2]
            $peaks+=[double]$Matches[3]
        }
    }
    if (!$fps.Count) {throw "No complete FSR samples after startup in $path"}
    [pscustomobject]@{
        Log=[IO.Path]::GetFileName($path)
        LargestFirst=$priority
        StartupHitches=$initial
        LaterHitches=$later
        Windows=$fps.Count
        MeanShownFPS=[math]::Round(($fps|Measure-Object -Average).Average,2)
        MeanWindowP99ms=[math]::Round(($p99|Measure-Object -Average).Average,2)
        WorstIntervalMs=($peaks|Measure-Object -Maximum).Maximum
    }
}
