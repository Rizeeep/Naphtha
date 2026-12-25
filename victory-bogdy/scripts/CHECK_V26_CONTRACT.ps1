# VIctory Bogdy V2.6: contract checks of the start scripts and the diff against V2.5.0. No GPU, no game, no build.
#
#  A. Trees intact: the diff against V2.5.0 touches nothing of tree/grass/foliage/LOD/mip bias/reflection, no
#     start script sets such a variable by default, and BOGDY_MIP_BIAS stays unset on the default profile.
#  B. Variables by vendor: the environment ENV_AMD.ps1 (PLAY and PREPARE) and linux\env_amd.sh give for an AMD, an
#     NVIDIA and an Intel PC (simulated adapter lists), with the V2.6 opt-ins on and off. A variable of one vendor
#     never reaches another vendor's PC.
#  C. Defaults parity: with every V2.6 switch off, the environment and the engine arguments (Windows and Linux
#     scripts) are the same as at V2.5.0 (-Baseline, default 10ad6aef), and equal to the golden JSON.
#  D. Process: no GitHub reference in the diff; CHECK_SWITCHES.ps1.
#
# The Rust half is `cargo test -p bogdy-contract` (switch classification, vendor gating) and
# `cargo test -p bogdy-game --test settings_golden` (settings defaults).
#
#   pwsh -File scripts\CHECK_V26_CONTRACT.ps1                      # this checkout against 10ad6aef
#   pwsh -File scripts\CHECK_V26_CONTRACT.ps1 -Root <worktree>     # audit another checkout (scripts and diff)
#   pwsh -File scripts\CHECK_V26_CONTRACT.ps1 -UpdateGolden        # only on 10ad6aef: rewrites the golden JSON
[CmdletBinding()]
param([string]$Root, [string]$Baseline = '10ad6aef', [switch]$UpdateGolden, [switch]$SkipLinux, [switch]$VerifyGolden, [string]$Report, [string]$Child)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

if ($Child) {
    # One simulated start of PLAY_AMD.ps1 / PREPARE_AMD.ps1 in a process of its own (the same device as CHECK_LINUX_PARITY.ps1).
    $spec = Get-Content -LiteralPath $Child -Raw | ConvertFrom-Json
    foreach ($item in @(Get-ChildItem env:BOGDY_*, env:VICTORY_* -ErrorAction SilentlyContinue)) { Remove-Item "env:$($item.Name)" }
    foreach ($p in $spec.env.PSObject.Properties) { Set-Item "env:$($p.Name)" $p.Value }
    $global:spec = $spec
    $global:captured = $null
    function Get-CimInstance {
        [CmdletBinding()] param([Parameter(Position = 0)][string]$ClassName)
        if ($ClassName -eq 'Win32_ComputerSystem') { return [pscustomobject]@{ TotalPhysicalMemory = [long]$global:spec.ram } }
        foreach ($gpu in $global:spec.gpus.Split(';')) {
            $id, $name = $gpu.Split('|', 2)
            [pscustomobject]@{ PNPDeviceID = "PCI\VEN_$($id.ToUpperInvariant())&DEV_0000"; Name = $name; CurrentVerticalResolution = [int]$global:spec.height }
        }
    }
    function Get-ItemPropertyValue { [CmdletBinding()] param($LiteralPath, $Name) [long]$global:spec.vram }
    function Get-Process { [CmdletBinding()] param([Parameter(Position = 0)]$Name) }
    function Start-Process {
        [CmdletBinding()] param($FilePath, $ArgumentList, $WorkingDirectory, [switch]$NoNewWindow, [switch]$PassThru, $RedirectStandardOutput, $RedirectStandardError)
        Set-Content -LiteralPath $RedirectStandardOutput -Value 'simulated'
        $seen = [ordered]@{}
        foreach ($item in @(Get-ChildItem env:BOGDY_*, env:VICTORY_* -ErrorAction SilentlyContinue)) { $seen[$item.Name] = $item.Value }
        $global:captured = @{ env = $seen; args = @($ArgumentList | ForEach-Object { "$_".Trim('"') }) }
        $p = [pscustomobject]@{ Handle = 0; ExitCode = 0 }
        $p | Add-Member -MemberType ScriptMethod -Name WaitForExit -Value { } -PassThru
    }
    $script = Join-Path $spec.root "scripts\$(if ($spec.mode -eq 'play') { 'PLAY_AMD.ps1' } else { 'PREPARE_AMD.ps1' })"
    $arguments = @{ Executable = (Join-Path $spec.root 'victory-amd.exe'); GameDirectory = $spec.game; CacheDirectory = $spec.cache
        LogDirectory = $spec.logs; DataDirectory = $spec.data }
    if ($spec.mode -eq 'play' -and $spec.env.PSObject.Properties['VICTORY_TEXTURE_PROFILE']) { $arguments.TextureProfile = $spec.env.VICTORY_TEXTURE_PROFILE }
    & $script @arguments *> $null
    if (!$global:captured) { throw 'the script did not reach the engine start' }
    Write-Output "@@DUMP@@$($global:captured | ConvertTo-Json -Compress -Depth 4)"
    exit 0
}

$repo = Split-Path -Parent $PSScriptRoot
if (!$Root) { $Root = $repo }
$Root = (Resolve-Path -LiteralPath $Root).Path
$golden = Join-Path $repo 'tests\golden\env-defaults-10ad6aef.json'
$git = (Get-Command git -ErrorAction Stop).Source
$pwsh = (Get-Process -Id $PID).Path
$results = [System.Collections.Generic.List[object]]::new()
function Add-Result([string]$Area, [string]$Name, [bool]$Ok, [string]$Detail = '') {
    $results.Add([pscustomobject]@{ Area = $Area; Name = $Name; Ok = $Ok; Detail = $Detail })
    Write-Output ("{0}  [{1}] {2}{3}" -f $(if ($Ok) { 'PASS' } else { 'FAIL' }), $Area, $Name, $(if ($Detail) { "`n      " + ($Detail -replace "`n", "`n      ") } else { '' }))
}
function Invoke-Git { & $git -c core.hooksPath=NUL -C $Root @args 2>&1 }

$temp = Join-Path ([IO.Path]::GetTempPath()) "victory-contract-$PID-$([guid]::NewGuid().ToString('N').Substring(0,8))"
New-Item -ItemType Directory -Force $temp | Out-Null
$before = @{}
foreach ($item in @(Get-ChildItem env:BOGDY_*, env:VICTORY_*, env:PARITY_*, env:DOTNET_PROCESSOR_COUNT -ErrorAction SilentlyContinue)) { $before[$item.Name] = $item.Value }
function Clear-CheckEnvironment { foreach ($item in @(Get-ChildItem env:BOGDY_*, env:VICTORY_*, env:PARITY_* -ErrorAction SilentlyContinue)) { Remove-Item "env:$($item.Name)" } }

try {
    # ---- the baseline's scripts, from git, in a folder of their own
    $baseTree = Join-Path $temp 'baseline'
    New-Item -ItemType Directory -Force $baseTree | Out-Null
    $tar = Join-Path $temp 'baseline.tar'
    & $git -c core.hooksPath=NUL -C $Root archive --format=tar -o $tar $Baseline scripts linux
    if ($LASTEXITCODE -ne 0) { throw "git archive $Baseline failed" }
    # The Windows tar: the one of Git Bash reads 'C:' as a host name.
    $winTar = Join-Path $env:SystemRoot 'System32\tar.exe'
    if (-not (Test-Path -LiteralPath $winTar)) { $winTar = 'tar' }
    & $winTar -xf $tar -C $baseTree
    if ($LASTEXITCODE -ne 0) { throw 'tar failed' }

    # =============================================== A. trees intact
    $changed = @(Invoke-Git diff --name-only $Baseline) + @(Invoke-Git ls-files -o --exclude-standard)
    $changed = @($changed | Where-Object { $_ -and $_ -notmatch '^(warning|fatal):' } | Sort-Object -Unique)
    $sensitive = '(?i)shaders[\\/]disabled|(^|[\\/_.-])(tree|trees|grass|foliage|vegetation|lod|mip_?bias)([\\/_.-]|$)'
    $hitFiles = @($changed | Where-Object { $_ -match $sensitive })
    Add-Result 'A' 'the diff touches no tree / grass / foliage / LOD / mip bias file' ($hitFiles.Count -eq 0) ($hitFiles -join "`n")

    $scan = @(Invoke-Git diff -U0 $Baseline -- crates apps scripts linux shaders)
    $term = '(?i)\b(trees?|grass|foliage|vegetation|lods?|mip_?bias|shadow_grass|skyline|reflection_quality|reflection)\b|BOGDY_[A-Z_]*(TREE|GRASS|FOLIAGE|LOD|MIP_BIAS)'
    # A line that only moves an existing mention (a longer list of options) is no change: the mentions of each file
    # (the term and the 12 characters after it) added and removed are compared as multisets.
    $file = ''; $plus = @{}; $minus = @{}
    foreach ($l in $scan) {
        if ($l -match '^\+\+\+ b/(.+)$') { $file = $Matches[1]; continue }
        if ($l -notmatch '^[+-](?![+-])') { continue }
        $body = $l.Substring(1).Trim()
        if ($file -match '\.(md|txt|json)$' -or $file -like 'crates/bogdy-contract/*' -or $file -like 'scripts/CHECK_V26_CONTRACT.ps1' -or $file -like 'scripts/v26-*') { continue }
        # Comments and the tests that forbid these names are not changes of behaviour.
        if ($body -match '^(//|#|///)' -or $body -match 'assert|should_(keep|not)') { continue }
        $bucket = if ($l[0] -eq '+') { $plus } else { $minus }
        foreach ($m in [regex]::Matches($body, "(?:$term).{0,12}")) {
            $k = "$file|$($m.Value.ToLowerInvariant())"
            $bucket[$k] = 1 + $(if ($bucket.ContainsKey($k)) { $bucket[$k] } else { 0 })
        }
    }
    $reviewed = @(Get-Content -LiteralPath (Join-Path $repo 'scripts\v26-reviewed-mentions.txt') | Where-Object { $_.Trim() -and $_ -notmatch '^\s*#' } |
        ForEach-Object { $p = $_ -split '\|'; [pscustomobject]@{ File = $p[0].Trim(); Text = $p[1]; Why = $p[2].Trim() } })
    $hits = [System.Collections.Generic.List[string]]::new()
    foreach ($k in @($plus.Keys) + @($minus.Keys) | Sort-Object -Unique) {
        $p = if ($plus.ContainsKey($k)) { $plus[$k] } else { 0 }; $m = if ($minus.ContainsKey($k)) { $minus[$k] } else { 0 }
        if ($p -ne $m) {
            $fileOf = $k.Split('|')[0]; $text = $k.Split('|', 2)[1]
            # scripts\v26-reviewed-mentions.txt: file | text | why it is only protective text (a human read each one).
            $ok = @($reviewed | Where-Object { $_.File -eq $fileOf -and $text.Contains($_.Text) })
            if ($ok.Count) { Write-Output "      (reviewed) $fileOf : '$text' - $($ok[0].Why)" } else { $hits.Add("$fileOf : '$text' added $p, removed $m") }
        }
    }
    Add-Result 'A' 'no added or removed code line mentions trees, grass, foliage, LOD, mip bias or reflections' ($hits.Count -eq 0) (($hits | Select-Object -First 12) -join "`n")

    foreach ($f in 'scripts/ENV_AMD.ps1', 'linux/env_amd.sh') {
        $now = Join-Path $Root $f; $then = Join-Path $baseTree $f
        $assign = { param($p) @(Get-Content -LiteralPath $p | Where-Object { $_ -match 'BOGDY_MIP_BIAS\s*=|BOGDY_MIP_BIAS=' } | ForEach-Object { $_.Trim() }) }
        $a = & $assign $now; $b = & $assign $then
        Add-Result 'A' "$f sets BOGDY_MIP_BIAS exactly as V2.5.0 (only for a test texture profile)" (($a -join '|') -ceq ($b -join '|')) "now: $($a -join ' ; ')`nV2.5.0: $($b -join ' ; ')"
    }

    # =============================================== simulated PCs
    $gb = 1GB
    $pcs = [ordered]@{
        'AMD 16 GB (RX 9060 XT)'  = @{ gpus = '1002|AMD Radeon RX 9060 XT'; vram = 16 * $gb; ram = 32 * $gb; cpus = 12; height = 1440 }
        'AMD 8 GB (RX 7600)'      = @{ gpus = '1002|AMD Radeon RX 7600'; vram = 8 * $gb; ram = 16 * $gb; cpus = 16; height = 1080 }
        'NVIDIA (RTX 4070)'       = @{ gpus = '10de|NVIDIA GeForce RTX 4070'; vram = 12 * $gb; ram = 32 * $gb; cpus = 16; height = 1440 }
        'NVIDIA (RTX 4050 6 GB)'  = @{ gpus = '10de|NVIDIA GeForce RTX 4050 Laptop GPU'; vram = 6 * $gb; ram = 16 * $gb; cpus = 12; height = 1080 }
        'Intel (Arc A770)'        = @{ gpus = '8086|Intel(R) Arc(TM) A770'; vram = 16 * $gb; ram = 16 * $gb; cpus = 12; height = 1440 }
        'GeForce beside a Ryzen'  = @{ gpus = '1002|AMD Radeon(TM) Graphics;10de|NVIDIA GeForce RTX 4070'; vram = 12 * $gb; ram = 32 * $gb; cpus = 16; height = 2160 }
    }
    $bash = $null
    if (!$SkipLinux) {
        $bash = @((Join-Path (Split-Path (Split-Path $git)) 'bin\bash.exe'), (Join-Path (Split-Path (Split-Path (Split-Path $git))) 'bin\bash.exe'),
            "$env:ProgramFiles\Git\bin\bash.exe") | Where-Object { Test-Path -LiteralPath $_ } | Select-Object -First 1
    }
    $runCounter = 0
    # Windows: PLAY_AMD / PREPARE_AMD of the tree $Tree. Linux: env_amd.sh of the same tree. Returns the normalized dump.
    function Get-Dump([string]$Tree, [string]$Label, [string]$Side, [string]$Mode, $Pc, [hashtable]$Env) {
        $script:runCounter++
        $dir = Join-Path $temp "$Label\$script:runCounter-$Side-$Mode"
        $release = Join-Path $dir 'root'
        New-Item -ItemType Directory -Force (Join-Path $release 'scripts'), (Join-Path $release 'fsr'), (Join-Path $dir 'game'), (Join-Path $dir 'logs'), (Join-Path $dir 'data') | Out-Null
        foreach ($name in 'ENV_AMD.ps1', 'PLAY_AMD.ps1', 'PREPARE_AMD.ps1', 'engine-switches.txt', 'default-settings.ini') {
            Copy-Item -LiteralPath (Join-Path $Tree "scripts\$name") -Destination (Join-Path $release 'scripts')
        }
        New-Item -ItemType File (Join-Path $release 'victory-amd.exe'), (Join-Path $dir 'game\game_scarlett_master.exe') | Out-Null
        $cache = Join-Path $dir 'cache'
        Clear-CheckEnvironment
        if ($Side -eq 'win') {
            $spec = @{ mode = $Mode; root = $release; game = (Join-Path $dir 'game'); cache = $cache; data = (Join-Path $dir 'data')
                logs = (Join-Path $dir 'logs'); gpus = $Pc.gpus; vram = [long]$Pc.vram; ram = [long]$Pc.ram; height = $Pc.height; env = $Env }
            $specFile = Join-Path $dir 'spec.json'
            $spec | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath $specFile -Encoding utf8
            $env:DOTNET_PROCESSOR_COUNT = "$($Pc.cpus)"
            $out = & $pwsh -NoProfile -File $PSCommandPath -Child $specFile 2>&1
            $line = @($out | ForEach-Object { "$_" } | Where-Object { $_.StartsWith('@@DUMP@@') }) | Select-Object -Last 1
            if (!$line) { throw "Windows side failed ($Label $Mode):`n$($out -join "`n")" }
            $dump = $line.Substring(8) | ConvertFrom-Json
            $vars = [ordered]@{}; foreach ($p in $dump.env.PSObject.Properties) { $vars[$p.Name] = "$($p.Value)" }
            $args2 = @($dump.args)
        }
        else {
            foreach ($k in $Env.Keys) { Set-Item "env:$k" $Env[$k] }
            $env:PARITY_GPUS = $Pc.gpus; $env:PARITY_VRAM = "$([long]$Pc.vram)"; $env:PARITY_RAM = "$([long]$Pc.ram)"
            $env:PARITY_CPUS = "$($Pc.cpus)"; $env:PARITY_HEIGHT = "$($Pc.height)"
            $fwd = { param($p) $p.Replace('\', '/') }
            $out = & $bash (& $fwd (Join-Path $Tree 'linux\tests\parity_dump.sh')) $Mode (& $fwd $release) (& $fwd $cache) (& $fwd (Join-Path $dir 'data')) (& $fwd (Join-Path $dir 'game')) 2>&1
            if ($LASTEXITCODE -ne 0) { throw "Linux side failed ($Label $Mode):`n$($out -join "`n")" }
            $vars = [ordered]@{}; $args2 = @()
            foreach ($l in $out | ForEach-Object { "$_" }) {
                if ($l.StartsWith('@E ')) { $k, $v = $l.Substring(3).Split('=', 2); $vars[$k] = $v }
                elseif ($l.StartsWith('@A ')) { $args2 += $l.Substring(3) }
            }
        }
        Clear-CheckEnvironment
        # Normalize: the run's own folders and the slash direction.
        $norm = {
            param($s)
            $s = "$s".Replace('\', '/')
            $t = $temp.Replace('\', '/')
            $s = $s -replace ('(?i)' + [regex]::Escape($t) + '/[^/]+/[^/]+'), '<RUN>'
            $s
        }
        $sorted = [ordered]@{}
        foreach ($k in ($vars.Keys | Sort-Object)) { $sorted[$k] = & $norm $vars[$k] }
        [ordered]@{ env = $sorted; args = @($args2 | ForEach-Object { & $norm $_ }) }
    }

    # =============================================== B. variables by vendor
    $amdOnlyName = '^BOGDY_(AMD_|SHADOW_TILE_MERGE|KEPT_MIPS_MB|HOST_MAX_WAVE|DSTORAGE_STAGING_MB|THIN_|FSR_FG_|OPT_|FEED_|CORE_THREADS|COLD_SKIP|SUBRENDER|PIPELINE_(FAMILY|HOLD)|KEEP_|PRELOAD_NO_DEPTH)'
    $nvOnlyName = '^BOGDY_NV_|^BOGDY_VRAM_(GUARD|TARGET_PCT)$'
    $table = [ordered]@{}   # pc -> mode -> dump
    foreach ($pc in $pcs.Keys) { $table[$pc] = Get-Dump $Root 'cur-b' 'win' 'play' $pcs[$pc] @{} }
    $vendorOf = @{ 'AMD' = @('AMD 16 GB (RX 9060 XT)', 'AMD 8 GB (RX 7600)'); 'NVIDIA' = @('NVIDIA (RTX 4070)', 'NVIDIA (RTX 4050 6 GB)'); 'INTEL' = @('Intel (Arc A770)') }
    foreach ($v in 'NVIDIA', 'INTEL') {
        foreach ($pc in $vendorOf[$v]) {
            $bad = @($table[$pc].env.Keys | Where-Object { $_ -match $amdOnlyName })
            Add-Result 'B' "$pc : no AMD-only variable in the environment" ($bad.Count -eq 0) ($bad -join ', ')
        }
    }
    foreach ($pc in $vendorOf['AMD'] + $vendorOf['INTEL']) {
        $bad = @($table[$pc].env.Keys | Where-Object { $_ -match $nvOnlyName -and $_ -notmatch '^BOGDY_VRAM_(GUARD|TARGET_PCT)$' })
        Add-Result 'B' "$pc : no NVIDIA-only variable in the environment" ($bad.Count -eq 0) ($bad -join ', ')
    }
    # The V2.6 opt-ins of the scripts: VICTORY_NV_SAFE_VRAM acts on NVIDIA alone.
    $withSafe = @{ VICTORY_NV_SAFE_VRAM = '1' }
    $safeNames = 'BOGDY_VRAM_GUARD', 'BOGDY_VRAM_TARGET_PCT'
    $nvidiaDiff = $null
    foreach ($pc in $pcs.Keys) {
        $on = Get-Dump $Root 'cur-b' 'win' 'play' $pcs[$pc] $withSafe
        $off = $table[$pc]
        $keys = @($on.env.Keys) + @($off.env.Keys) | Where-Object { $_ -ne 'VICTORY_NV_SAFE_VRAM' } | Sort-Object -Unique
        $diff = @($keys | Where-Object { "$($on.env[$_])" -cne "$($off.env[$_])" } | ForEach-Object { "$_ : '$($off.env[$_])' -> '$($on.env[$_])'" })
        $isNv = $pc -like 'NVIDIA*'
        if ($pc -like 'GeForce beside*') { continue }
        if ($isNv) {
            $stray = @($keys | Where-Object { "$($on.env[$_])" -cne "$($off.env[$_])" -and $_ -notin $safeNames })
            Add-Result 'B' "$pc : VICTORY_NV_SAFE_VRAM=1 changes only the VRAM guard and target" ($stray.Count -eq 0) ($diff -join "`n")
            $nvidiaDiff = $diff
        }
        else {
            Add-Result 'B' "$pc : VICTORY_NV_SAFE_VRAM=1 changes nothing" ($diff.Count -eq 0) ($diff -join "`n")
        }
    }
    # An engine switch the user sets must reach the engine (ENV_AMD keeps only the names in engine-switches.txt).
    $switchList = @(Get-Content -LiteralPath (Join-Path $Root 'scripts\engine-switches.txt'))
    $v26 = @(Get-Content -LiteralPath (Join-Path $repo 'scripts\v26-vendor-table.txt') | Where-Object { $_ -match '^BOGDY_' } | ForEach-Object { ($_ -split '\|')[0].Trim() })
    $enterEngine = @($v26 | Where-Object { $_ -in $switchList })
    $sourceText = (Get-ChildItem -LiteralPath (Join-Path $Root 'crates'), (Join-Path $Root 'apps') -Recurse -Filter *.rs -File | Where-Object { $_.FullName -notmatch '[\\/]bogdy-contract[\\/]' } | ForEach-Object { [IO.File]::ReadAllText($_.FullName) }) -join "`n"
    $readByEngine = @($v26 | Where-Object { $sourceText.Contains("`"$_`"") })
    $missing = @($readByEngine | Where-Object { $_ -notin $switchList })
    $pending = @($v26 | Where-Object { $_ -notin $readByEngine -and $_ -notin $switchList })
    Add-Result 'B' 'every table switch the engine source reads is in scripts\engine-switches.txt (else ENV_AMD.ps1 drops it before the engine)' ($missing.Count -eq 0) ("read by the engine and missing from the list in ${Root}: " + ($missing -join ', '))
    if ($pending.Count) { Write-Output "      (info) table switches this checkout does not have yet (other branches): $($pending -join ', ')" }
    if ($enterEngine.Count) {
        $envSwitches = @{}; foreach ($n in $enterEngine) { $envSwitches[$n] = '1' }
        $kept = Get-Dump $Root 'cur-b' 'win' 'play' $pcs['NVIDIA (RTX 4070)'] $envSwitches
        Write-Output "      (info) switches set by hand on the NVIDIA PC that survive ENV_AMD.ps1: $((@($enterEngine | Where-Object { $kept.env.Contains($_) }) -join ', '))"
    }

    # =============================================== C. defaults parity (all V2.6 switches off)
    $cases = [ordered]@{
        'AMD 16 GB'            = $pcs['AMD 16 GB (RX 9060 XT)']
        'AMD 8 GB'             = $pcs['AMD 8 GB (RX 7600)']
        'NVIDIA'               = $pcs['NVIDIA (RTX 4070)']
        'Intel'                = $pcs['Intel (Arc A770)']
        'GeForce beside Ryzen' = $pcs['GeForce beside a Ryzen']
    }
    $extra = @{ 'launcher keys' = @{ VICTORY_LAUNCHER_SWITCHES = 'FRAME_GENERATOR=fsr;RT=hardware;UPSCALER_SCALE=quality;FRAME_GENERATION=2x;REVERB_BYPASS=1;ULTRAWIDE=on;VRAM_TARGET_PCT=80'; VICTORY_TEXTURE_ROOM_PERCENT = '80' }
                'texture profile' = @{ VICTORY_TEXTURE_PROFILE = 'max-distance'; VICTORY_TEXTURE_ROOM_PERCENT = '89' } }
    $sides = @('win'); if ($bash) { $sides += 'sh' }
    $dumps = [ordered]@{}
    foreach ($c in $cases.Keys) {
        foreach ($mode in 'play', 'prepare') {
            foreach ($side in $sides) {
                foreach ($variant in '(none)', 'launcher keys', 'texture profile') {
                    $e = if ($variant -eq '(none)') { @{} } else { $extra[$variant] }
                    if ($variant -ne '(none)' -and $c -notin 'AMD 16 GB', 'NVIDIA') { continue }
                    $key = "$c | $variant | $mode | $side"
                    $dumps[$key] = [pscustomobject]@{
                        current  = Get-Dump $Root 'cur-c' $side $mode $cases[$c] $e
                        baseline = if ($UpdateGolden -or $VerifyGolden) { Get-Dump $baseTree 'base-c' $side $mode $cases[$c] $e } else { $null }
                    }
                }
            }
        }
    }
    if (!$bash) { Write-Output 'SKIP  [C] Linux side: Git Bash not found (or -SkipLinux): only the Windows scripts were compared' }
    $goldenObject = [ordered]@{}
    if ($UpdateGolden -or $VerifyGolden) { foreach ($k in $dumps.Keys) { $goldenObject[$k] = $dumps[$k].baseline } }
    if ($UpdateGolden) {
        if (!$bash) { throw 'the golden file needs the Linux side (Git Bash)' }
        $goldenObject | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath $golden -Encoding utf8
        Write-Output "golden written: $golden ($($dumps.Count) cases)"
    }
    $goldenText = if (Test-Path -LiteralPath $golden) { (Get-Content -LiteralPath $golden -Raw) } else { $null }
    if (!$goldenText) { throw "the golden file is missing: $golden" }
    if ($UpdateGolden -or $VerifyGolden) {
        $liveBase = $goldenObject | ConvertTo-Json -Depth 6
    }
    else {
        $stored = $goldenText | ConvertFrom-Json -AsHashtable
        foreach ($k in $dumps.Keys) { $dumps[$k].baseline = $stored[$k] }
    }
    if (($UpdateGolden -or $VerifyGolden) -and $bash) {
        Add-Result 'C' "the golden JSON equals what $Baseline's own scripts give now ($($dumps.Count) cases)" ($goldenText.Trim() -ceq $liveBase.Trim()) 'regenerate it only on the baseline commit with -UpdateGolden'
    }
    # Differences from V2.5.0 that V2.6 makes on purpose: scripts\v26-parity-exceptions.txt, one per line:
    # case regex | variable | value now | reason. An exception is printed, and only that exact value is accepted.
    $exceptions = @(Get-Content -LiteralPath (Join-Path $repo 'scripts\v26-parity-exceptions.txt') | Where-Object { $_.Trim() -and $_ -notmatch '^\s*#' } |
        ForEach-Object { $p = $_ -split '\|'; [pscustomobject]@{ Case = $p[0].Trim(); Name = $p[1].Trim(); Value = $p[2].Trim(); Reason = $p[3].Trim() } })
    $declared = [System.Collections.Generic.HashSet[string]]::new()
    $drift = [System.Collections.Generic.List[string]]::new()
    foreach ($k in $dumps.Keys) {
        $a = $dumps[$k].current; $b = $dumps[$k].baseline
        if (!$b) { $drift.Add("$k : no golden entry (regenerate with -UpdateGolden on $Baseline)"); continue }
        foreach ($name in @($a.env.Keys) + @($b.env.Keys) | Sort-Object -Unique) {
            $x = if ($a.env.Contains($name)) { "$($a.env[$name])" } else { '(unset)' }
            $y = if ($b.env.Contains($name)) { "$($b.env[$name])" } else { '(unset)' }
            if ($x -cne $y) {
                $ex = @($exceptions | Where-Object { $k -match $_.Case -and $_.Name -eq $name -and $_.Value -ceq $x -and $y -ceq '(unset)' })
                if ($ex.Count) { [void]$declared.Add("$name=$x (V2.6, $($ex[0].Reason))") } else { $drift.Add("$k : $name now '$x', V2.5.0 '$y'") }
            }
        }
        if ((@($a.args) -join ' ') -cne (@($b.args) -join ' ')) { $drift.Add("$k : engine arguments now '$(@($a.args) -join ' ')', V2.5.0 '$(@($b.args) -join ' ')'") }
    }
    foreach ($d in $declared) { Write-Output "      (declared exception) $d" }
    Add-Result 'C' "environment and engine arguments equal to $Baseline in $($dumps.Count) cases (3 vendors, play and prepare, Windows and Linux scripts)" ($drift.Count -eq 0) (($drift | Select-Object -First 15) -join "`n")
    # Trees: the default environments hold nothing of them.
    $treeVars = [System.Collections.Generic.List[string]]::new()
    foreach ($k in $dumps.Keys | Where-Object { $_ -like '* | (none) | *' }) {
        foreach ($name in $dumps[$k].current.env.Keys) { if ($name -match 'MIP_BIAS|LOD|TREE|GRASS|FOLIAGE|VEGETATION') { $treeVars.Add("$k : $name=$($dumps[$k].current.env[$name])") } }
    }
    Add-Result 'A' 'no start script sets a tree / grass / LOD / mip bias variable by default (MIP_BIAS off), on any vendor, Windows or Linux' ($treeVars.Count -eq 0) ($treeVars -join "`n")

    # =============================================== D. process
    # Built from parts so that this very line is not a match of itself.
    $ghPattern = '(?i)' + ('git' + 'hub') + '\.com|' + ('git' + 'hub') + '\.io|' + ('git' + 'hub') + 'usercontent'
    $added = @(Invoke-Git diff -U0 $Baseline | Where-Object { $_ -match '^\+(?!\+\+)' -and $_ -match $ghPattern })
    Add-Result 'D' 'no GitHub address in the added lines' ($added.Count -eq 0) (($added | Select-Object -First 5) -join "`n")
    $sw = & $pwsh -NoProfile -File (Join-Path $Root 'scripts\CHECK_SWITCHES.ps1') 2>&1
    Add-Result 'D' 'CHECK_SWITCHES.ps1 (engine-switches.txt is what the engine reads)' ($LASTEXITCODE -eq 0) ((@($sw) | Select-Object -Last 6 | ForEach-Object { "$_" }) -join "`n")

    # ---- the table of variables by vendor, for the record
    if ($Report) {
        $names = $table.Values | ForEach-Object { $_.env.Keys } | Sort-Object -Unique
        $lines = @(('| variable | ' + (($pcs.Keys) -join ' | ') + ' |'), ('|---|' + ('---|' * $pcs.Count)))
        foreach ($n in $names) { $lines += "| $n | " + ((@($pcs.Keys) | ForEach-Object { if ($table[$_].env.Contains($n)) { $table[$_].env[$n] } else { '-' } }) -join ' | ') + ' |' }
        Set-Content -LiteralPath $Report -Value $lines -Encoding utf8
    }
}
finally {
    Clear-CheckEnvironment
    Remove-Item env:DOTNET_PROCESSOR_COUNT -ErrorAction SilentlyContinue
    foreach ($k in $before.Keys) { Set-Item "env:$k" $before[$k] }
    if (Test-Path -LiteralPath $temp) { Remove-Item -LiteralPath $temp -Recurse -Force -ErrorAction SilentlyContinue }
}

$failed = @($results | Where-Object { -not $_.Ok })
Write-Output "v26 contract: $($results.Count - $failed.Count) passed, $($failed.Count) failed (checkout $Root against $Baseline)"
if ($failed.Count) { exit 1 }
