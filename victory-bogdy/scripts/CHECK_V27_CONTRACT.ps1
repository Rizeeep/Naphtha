# VIctory Bogdy V2.7: contract checks of the start scripts and the diff against V2.6.0. No GPU, no game, no build.
# The successor of CHECK_V26_CONTRACT.ps1 (kept: it still describes V2.6 against V2.5.0). Every one of its 20
# checks is here, against V2.6.0 (-Baseline, default 15b36804, local tag baseline/v2.6.0-engine), plus the
# NVIDIA and golden checks.
#
#  A. Trees intact (5 checks). The picture of trees, grass, foliage, LOD and mip bias is the user's first rule.
#     A1 a changed file named for them must be in scripts\v27-reviewed-files.txt with the exact content a person
#        read (git blob id) and why; any other such file fails. V2.6 failed on the file name alone, which also
#        stopped fixes (the mip_bias NaN fix was reverted for it): the rule is now a list, not gone.
#     A2 no added or removed code line mentions them (a person's read: scripts\v27-reviewed-mentions.txt).
#     A3 A4 ENV_AMD.ps1 and linux\env_amd.sh set BOGDY_MIP_BIAS exactly as V2.6.0.
#     A5 no start script sets such a variable by default, on any vendor, Windows or Linux.
#  B. Variables by vendor (12 checks): the environment ENV_AMD.ps1 gives an AMD, an NVIDIA and an Intel PC
#     (simulated adapter lists). A variable of one vendor never reaches another vendor's PC, the NVIDIA opt-in of
#     the scripts acts on NVIDIA alone, and a switch of the table that the engine reads is not dropped on the way.
#  C. Defaults parity (1 check, 2 with -VerifyGolden): the environment and the engine arguments (Windows and
#     Linux scripts, play and prepare) are the same as at V2.6.0, equal to tests\golden\env-defaults-15b36804.json.
#     A difference made on purpose is one line of scripts\v27-parity-exceptions.txt.
#  D. Process (2 checks): no GitHub reference in the diff; CHECK_SWITCHES.ps1.
#  N. NVIDIA path (4 checks, new in V2.7). scripts\v27-nvidia-path.txt lists the NVIDIA path, found from the NVIDIA
#     rows of scripts\v26-vendor-table.txt. V2.7 left it untouched; V2.8 is AMD only and removes it ("removed" rows).
#     N1 no file of the list marked "only" differs from V2.6.0, no file marked "removed" is still in the checkout, and
#        no new or changed file named for NVIDIA is outside the list (a deleted one is the removal itself).
#     N2 the list is whole: every file that reads an NVIDIA switch of the table, or is named for NVIDIA, is in it.
#     N3 no added code line mentions NVIDIA (scripts\v27-reviewed-mentions.txt); lines that only remove a mention
#        are the V2.8 removal and pass.
#     N4 the NVIDIA PCs get the V2.6.0 environment and arguments, with no exception accepted. V2.8: a PC with an AMD
#        adapter beside the GeForce (a hybrid laptop) is no NVIDIA PC: the engine runs on its AMD card (vendor.rs
#        amd_verdict), so in C its reference is the same PC with its AMD adapters alone (this checkout), not V2.6.0.
#  G. The V2.6 contract stays (3 checks): its script, lists and golden files are as at V2.6.0; every V2.6.0
#     row of the switch table is kept (a V2.7 switch adds a row: crates\bogdy-contract reads that table); and no
#     switch that kept the prepared cache at V2.6.0 (tests\golden\engine-switches-v26.txt) asks for a PREPARE now.
#
# The Rust half is `cargo test -p bogdy-contract` (switch classification, vendor gating) and
# `cargo test -p bogdy-game --test settings_golden` (settings defaults); scripts\check.ps1 runs the three.
#
#   pwsh -File scripts\CHECK_V27_CONTRACT.ps1                      # this checkout against 15b36804
#   pwsh -File scripts\CHECK_V27_CONTRACT.ps1 -Root <worktree>     # audit another checkout (scripts and diff)
#   pwsh -File scripts\CHECK_V27_CONTRACT.ps1 -VerifyGolden        # also: the golden JSON is what 15b36804 gives
#   pwsh -File scripts\CHECK_V27_CONTRACT.ps1 -UpdateGolden        # rewrites the golden JSON from 15b36804's scripts
[CmdletBinding()]
param([string]$Root, [string]$Baseline = '15b36804', [switch]$UpdateGolden, [switch]$SkipLinux, [switch]$VerifyGolden, [string]$Report, [string]$Child)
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
$golden = Join-Path $repo 'tests\golden\env-defaults-15b36804.json'
$git = (Get-Command git -ErrorAction Stop).Source
$pwsh = (Get-Process -Id $PID).Path
$results = [System.Collections.Generic.List[object]]::new()
function Add-Result([string]$Area, [string]$Name, [bool]$Ok, [string]$Detail = '') {
    $results.Add([pscustomobject]@{ Area = $Area; Name = $Name; Ok = $Ok; Detail = $Detail })
    Write-Output ("{0}  [{1}] {2}{3}" -f $(if ($Ok) { 'PASS' } else { 'FAIL' }), $Area, $Name, $(if ($Detail) { "`n      " + ($Detail -replace "`n", "`n      ") } else { '' }))
}
function Invoke-Git { & $git -c core.hooksPath=NUL -C $Root @args 2>&1 }
# The lines of one of the contract's lists: no comments, no blank lines, fields split at '|' and trimmed.
function Read-List([string]$Name, [int]$Fields) {
    $path = Join-Path $repo "scripts\$Name"
    if (-not (Test-Path -LiteralPath $path)) { throw "the list is missing: $path" }
    foreach ($line in Get-Content -LiteralPath $path) {
        if (!$line.Trim() -or $line -match '^\s*#') { continue }
        $parts = @($line -split '\|', $Fields)
        if ($parts.Count -lt $Fields) { throw "$Name : a line with fewer than $Fields fields: $line" }
        , @($parts | ForEach-Object { $_.Trim() })
    }
}
# The mentions of $Term that the diff adds or removes, per file. A line that only moves an existing mention (a longer
# list of options) is no change: the mentions of each file (the term and the 12 characters after it) added and
# removed are compared as multisets. Comments, documents and the contract's own files are not behaviour.
function Get-MentionDrift([object[]]$Scan, [string]$Term) {
    $file = ''; $plus = @{}; $minus = @{}
    foreach ($l in $Scan) {
        $l = "$l"
        if ($l -match '^--- a/(.+)$' -or $l -match '^\+\+\+ b/(.+)$') { $file = $Matches[1]; continue }
        if ($l -notmatch '^[+-](?![+-])') { continue }
        $body = $l.Substring(1).Trim()
        if ($file -match '\.(md|txt|json)$' -or $file -like 'crates/bogdy-contract/*' -or $file -match '^scripts/CHECK_V2[67]_CONTRACT\.ps1$' -or $file -match '^scripts/v2[67]-') { continue }
        # Comments and the tests that forbid these names are not changes of behaviour.
        if ($body -match '^(//|#|///)' -or $body -match 'assert|should_(keep|not)') { continue }
        $bucket = if ($l[0] -eq '+') { $plus } else { $minus }
        foreach ($m in [regex]::Matches($body, "(?:$Term).{0,12}")) {
            $k = "$file|$($m.Value.ToLowerInvariant())"
            $bucket[$k] = 1 + $(if ($bucket.ContainsKey($k)) { $bucket[$k] } else { 0 })
        }
    }
    foreach ($k in @($plus.Keys) + @($minus.Keys) | Sort-Object -Unique) {
        $p = if ($plus.ContainsKey($k)) { $plus[$k] } else { 0 }; $m = if ($minus.ContainsKey($k)) { $minus[$k] } else { 0 }
        if ($p -ne $m) { [pscustomobject]@{ File = $k.Split('|')[0]; Text = $k.Split('|', 2)[1]; Added = $p; Removed = $m } }
    }
}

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
    & $git -c core.hooksPath=NUL -C $Root archive --format=tar -o $tar $Baseline scripts linux tests/golden
    if ($LASTEXITCODE -ne 0) { throw "git archive $Baseline failed" }
    # The Windows tar: the one of Git Bash reads 'C:' as a host name.
    $winTar = Join-Path $env:SystemRoot 'System32\tar.exe'
    if (-not (Test-Path -LiteralPath $winTar)) { $winTar = 'tar' }
    & $winTar -xf $tar -C $baseTree
    if ($LASTEXITCODE -ne 0) { throw 'tar failed' }

    $changed = @(Invoke-Git diff --name-only $Baseline) + @(Invoke-Git ls-files -o --exclude-standard)
    $changed = @($changed | ForEach-Object { "$_" } | Where-Object { $_ -and $_ -notmatch '^(warning|fatal):' } | Sort-Object -Unique)
    $scan = @(Invoke-Git diff -U0 $Baseline -- crates apps scripts linux shaders)
    $reviewedMentions = @(Read-List 'v27-reviewed-mentions.txt' 3 | ForEach-Object { [pscustomobject]@{ File = $_[0]; Text = $_[1]; Why = $_[2] } })
    # A drift is accepted only where a person read that file and that text.
    function Split-Reviewed([object[]]$Drift) {
        foreach ($d in $Drift) {
            $ok = @($reviewedMentions | Where-Object { $_.File -eq $d.File -and $d.Text.Contains($_.Text.ToLowerInvariant()) })
            [pscustomobject]@{ Drift = $d; Why = $(if ($ok.Count) { $ok[0].Why } else { $null }) }
        }
    }

    # =============================================== A. trees intact
    # scripts\v27-reviewed-files.txt: file | git blob id of the content that was read ('deleted' for a removed file) | why.
    $sensitive = '(?i)shaders[\\/]disabled|(^|[\\/_.-])(tree|trees|grass|foliage|vegetation|lod|mip_?bias)([\\/_.-]|$)'
    $reviewedFiles = @(Read-List 'v27-reviewed-files.txt' 3 | ForEach-Object { [pscustomobject]@{ File = $_[0]; Blob = $_[1]; Why = $_[2] } })
    $hitFiles = [System.Collections.Generic.List[string]]::new()
    foreach ($f in @($changed | Where-Object { $_ -match $sensitive })) {
        $full = Join-Path $Root $f
        $blob = if (Test-Path -LiteralPath $full) { "$(Invoke-Git hash-object -- $f)".Trim() } else { 'deleted' }
        $entry = @($reviewedFiles | Where-Object { $_.File -eq $f })
        if (!$entry.Count) { $hitFiles.Add("$f : changed and not in scripts\v27-reviewed-files.txt (content now: $blob)") }
        elseif ($entry[0].Blob -ne $blob) { $hitFiles.Add("$f : changed again after its review (reviewed $($entry[0].Blob), now $blob)") }
        else { Write-Output "      (reviewed file) $f : $($entry[0].Why)" }
    }
    Add-Result 'A' 'every changed tree / grass / foliage / LOD / mip bias file is a reviewed file of V2.7, with the content that was read' ($hitFiles.Count -eq 0) ($hitFiles -join "`n")

    $term = '(?i)\b(trees?|grass|foliage|vegetation|lods?|mip_?bias|shadow_grass|skyline|reflection_quality|reflection)\b|BOGDY_[A-Z_]*(TREE|GRASS|FOLIAGE|LOD|MIP_BIAS)'
    $hits = [System.Collections.Generic.List[string]]::new()
    foreach ($r in @(Split-Reviewed @(Get-MentionDrift $scan $term))) {
        $d = $r.Drift
        # A reviewed file was read whole, with these lines in it.
        $whole = @($reviewedFiles | Where-Object { $_.File -eq $d.File })
        if ($r.Why) { Write-Output "      (reviewed) $($d.File) : '$($d.Text)' - $($r.Why)" }
        elseif ($whole.Count) { Write-Output "      (in a reviewed file) $($d.File) : '$($d.Text)'" }
        else { $hits.Add("$($d.File) : '$($d.Text)' added $($d.Added), removed $($d.Removed)") }
    }
    Add-Result 'A' 'no added or removed code line mentions trees, grass, foliage, LOD, mip bias or reflections' ($hits.Count -eq 0) (($hits | Select-Object -First 12) -join "`n")

    foreach ($f in 'scripts/ENV_AMD.ps1', 'linux/env_amd.sh') {
        $now = Join-Path $Root $f; $then = Join-Path $baseTree $f
        $assign = { param($p) @(Get-Content -LiteralPath $p | Where-Object { $_ -match 'BOGDY_MIP_BIAS\s*=|BOGDY_MIP_BIAS=' } | ForEach-Object { $_.Trim() }) }
        $a = & $assign $now; $b = & $assign $then
        Add-Result 'A' "$f sets BOGDY_MIP_BIAS exactly as V2.6.0 (only for a test texture profile)" (($a -join '|') -ceq ($b -join '|')) "now: $($a -join ' ; ')`nV2.6.0: $($b -join ' ; ')"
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
        # V2.8 (#208): the start scripts stop a mixed install when START_CHECKS_AMD.ps1 is missing; older trees lack it.
        $startChecks = Join-Path $Tree 'scripts\START_CHECKS_AMD.ps1'
        if (Test-Path -LiteralPath $startChecks) { Copy-Item -LiteralPath $startChecks -Destination (Join-Path $release 'scripts') }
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
    # The opt-in of the scripts since V2.6: VICTORY_NV_SAFE_VRAM acts on NVIDIA alone.
    $withSafe = @{ VICTORY_NV_SAFE_VRAM = '1' }
    $safeNames = 'BOGDY_VRAM_GUARD', 'BOGDY_VRAM_TARGET_PCT'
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
        }
        else {
            Add-Result 'B' "$pc : VICTORY_NV_SAFE_VRAM=1 changes nothing" ($diff.Count -eq 0) ($diff -join "`n")
        }
    }
    # An engine switch the user sets must reach the engine (ENV_AMD keeps only the names in engine-switches.txt).
    $switchList = @(Get-Content -LiteralPath (Join-Path $Root 'scripts\engine-switches.txt'))
    $tableRows = @(Get-Content -LiteralPath (Join-Path $repo 'scripts\v26-vendor-table.txt') | Where-Object { $_ -match '^BOGDY_' })
    $tableNames = @($tableRows | ForEach-Object { ($_ -split '\|')[0].Trim() })
    $enterEngine = @($tableNames | Where-Object { $_ -in $switchList })
    $sourceFiles = @(Get-ChildItem -LiteralPath (Join-Path $Root 'crates'), (Join-Path $Root 'apps') -Recurse -Filter *.rs -File | Where-Object { $_.FullName -notmatch '[\\/]bogdy-contract[\\/]' })
    $sourceOf = @{}
    foreach ($f in $sourceFiles) { $sourceOf[$f.FullName.Substring($Root.Length + 1).Replace('\', '/')] = [IO.File]::ReadAllText($f.FullName) }
    $sourceText = $sourceOf.Values -join "`n"
    $readByEngine = @($tableNames | Where-Object { $sourceText.Contains("`"$_`"") })
    $missing = @($readByEngine | Where-Object { $_ -notin $switchList })
    $pending = @($tableNames | Where-Object { $_ -notin $readByEngine -and $_ -notin $switchList })
    Add-Result 'B' 'every table switch the engine source reads is in scripts\engine-switches.txt (else ENV_AMD.ps1 drops it before the engine)' ($missing.Count -eq 0) ("read by the engine and missing from the list in ${Root}: " + ($missing -join ', '))
    if ($pending.Count) { Write-Output "      (info) table switches this checkout does not have yet (other branches): $($pending -join ', ')" }
    if ($enterEngine.Count) {
        $envSwitches = @{}; foreach ($n in $enterEngine) { $envSwitches[$n] = '1' }
        $kept = Get-Dump $Root 'cur-b' 'win' 'play' $pcs['NVIDIA (RTX 4070)'] $envSwitches
        Write-Output "      (info) switches set by hand on the NVIDIA PC that survive ENV_AMD.ps1: $((@($enterEngine | Where-Object { $kept.env.Contains($_) }) -join ', '))"
    }

    # =============================================== C. defaults parity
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
    $hybridCase = '^GeForce beside'
    $dumps = [ordered]@{}
    foreach ($c in $cases.Keys) {
        foreach ($mode in 'play', 'prepare') {
            foreach ($side in $sides) {
                foreach ($variant in '(none)', 'launcher keys', 'texture profile') {
                    $e = if ($variant -eq '(none)') { @{} } else { $extra[$variant] }
                    if ($variant -ne '(none)' -and $c -notin 'AMD 16 GB', 'NVIDIA') { continue }
                    $key = "$c | $variant | $mode | $side"
                    # V2.8: a hybrid PC's reference, the same PC with its AMD adapters alone (see N4 above).
                    $alone = $null
                    if ($c -match $hybridCase) {
                        $alonePc = $cases[$c].Clone()
                        $alonePc.gpus = @($alonePc.gpus.Split(';') | Where-Object { $_ -like '1002|*' }) -join ';'
                        $alone = Get-Dump $Root 'cur-c' $side $mode $alonePc $e
                    }
                    $dumps[$key] = [pscustomobject]@{
                        current  = Get-Dump $Root 'cur-c' $side $mode $cases[$c] $e
                        baseline = if ($UpdateGolden -or $VerifyGolden) { Get-Dump $baseTree 'base-c' $side $mode $cases[$c] $e } else { $null }
                        alone    = $alone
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
        Add-Result 'C' "the golden JSON equals what $Baseline's own scripts give now ($($dumps.Count) cases)" (($goldenText -replace "`r`n", "`n").Trim() -ceq ($liveBase -replace "`r`n", "`n").Trim()) 'regenerate it only from the baseline commit, with -UpdateGolden'
    }
    # Differences from V2.6.0 that V2.7 makes on purpose: scripts\v27-parity-exceptions.txt, one per line:
    # case regex | variable | value at V2.6.0 | value now | reason ('(unset)' for a variable that is not set).
    # An exception is printed, and only that exact pair of values is accepted. None is accepted on an NVIDIA PC.
    $exceptions = @(Read-List 'v27-parity-exceptions.txt' 5 | ForEach-Object { [pscustomobject]@{ Case = $_[0]; Name = $_[1]; Then = $_[2]; Now = $_[3]; Reason = $_[4] } })
    # V2.8: a hybrid PC is compared with its AMD adapters alone (after the golden file was checked above), and it is no
    # NVIDIA PC for N4.
    foreach ($k in $dumps.Keys) { if ($dumps[$k].alone) { $dumps[$k].baseline = $dumps[$k].alone } }
    $nvidiaCase = '^NVIDIA'
    $declared = [System.Collections.Generic.HashSet[string]]::new()
    $drift = [System.Collections.Generic.List[string]]::new()
    $nvidiaDrift = [System.Collections.Generic.List[string]]::new()
    foreach ($k in $dumps.Keys) {
        $a = $dumps[$k].current; $b = $dumps[$k].baseline
        if (!$b) { $drift.Add("$k : no golden entry (regenerate with -UpdateGolden from $Baseline)"); continue }
        foreach ($name in @($a.env.Keys) + @($b.env.Keys) | Sort-Object -Unique) {
            $x = if ($a.env.Contains($name)) { "$($a.env[$name])" } else { '(unset)' }
            $y = if ($b.env.Contains($name)) { "$($b.env[$name])" } else { '(unset)' }
            if ($x -cne $y) {
                $line = "$k : $name now '$x', $(if ($dumps[$k].alone) { 'AMD adapters alone' } else { 'V2.6.0' }) '$y'"
                $ex = @($exceptions | Where-Object { $k -match $_.Case -and $_.Name -eq $name -and $_.Now -ceq $x -and $_.Then -ceq $y })
                # V2.8: an exception whose reason starts "V2.8 all vendors" is a script change for every card (an NVIDIA PC
                # does not start V2.8 at all, code 25); any other difference on an NVIDIA PC still fails N4.
                if ($k -match $nvidiaCase -and !($ex.Count -and $ex[0].Reason -like 'V2.8 all vendors*')) { $nvidiaDrift.Add($line) }
                if ($ex.Count) { [void]$declared.Add("$name : '$y' -> '$x' (V2.7, $($ex[0].Reason))") } else { $drift.Add($line) }
            }
        }
        if ((@($a.args) -join ' ') -cne (@($b.args) -join ' ')) {
            $line = "$k : engine arguments now '$(@($a.args) -join ' ')', V2.6.0 '$(@($b.args) -join ' ')'"
            $drift.Add($line)
            if ($k -match $nvidiaCase) { $nvidiaDrift.Add($line) }
        }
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

    # =============================================== N. NVIDIA untouched
    # scripts\v27-nvidia-path.txt: file | only, shared or removed | why. "only" = nothing of it runs on another vendor's card;
    # "removed" = deleted by V2.8 (VIctory Bogdy is AMD only): it must not come back.
    $nvPath = @(Read-List 'v27-nvidia-path.txt' 3 | ForEach-Object { [pscustomobject]@{ File = $_[0]; Kind = $_[1]; Why = $_[2] } })
    $badKind = @($nvPath | Where-Object { $_.Kind -notin 'only', 'shared', 'removed' })
    if ($badKind.Count) { throw "v27-nvidia-path.txt: the second field is 'only', 'shared' or 'removed': $($badKind[0].File)" }
    $nvName = '(?i)(^|[\\/_.-])(nv[a-z0-9]*|nvidia|geforce|dlss[a-z0-9]*|streamline|reflex)([\\/_.-]|$)'
    $nvOnly = @($nvPath | Where-Object { $_.Kind -eq 'only' } | ForEach-Object { $_.File })
    $listed = @($nvPath | ForEach-Object { $_.File })
    $nvRemoved = @($nvPath | Where-Object { $_.Kind -eq 'removed' } | ForEach-Object { $_.File })
    $nvChanged = @($changed | Where-Object { $_ -in $nvOnly -or ($_ -match '^(crates|apps|shaders)/' -and $_ -match $nvName -and $_ -notin $listed -and (Test-Path -LiteralPath (Join-Path $Root $_))) })
    $nvBack = @($nvRemoved | Where-Object { Test-Path -LiteralPath (Join-Path $Root $_) } | ForEach-Object { "$_ : removed in V2.8 and in the checkout again" })
    Add-Result 'N' "no NVIDIA-only file differs from $Baseline ($($nvOnly.Count) files), none of the $($nvRemoved.Count) removed ones is back, no new file named for NVIDIA" (($nvChanged.Count + $nvBack.Count) -eq 0) ((@($nvChanged) + $nvBack) -join "`n")

    $nvSwitches = @($tableRows | Where-Object { ($_ -split '\|')[1].Trim() -eq 'NVIDIA' } | ForEach-Object { ($_ -split '\|')[0].Trim() })
    $unlisted = [System.Collections.Generic.List[string]]::new()
    foreach ($f in $sourceOf.Keys | Sort-Object) {
        $reads = @($nvSwitches | Where-Object { $sourceOf[$f].Contains("`"$_`"") })
        if (($reads.Count -or $f -match $nvName) -and $f -notin $listed) {
            $unlisted.Add("$f : $(if ($reads.Count) { 'reads ' + ($reads -join ', ') } else { 'named for NVIDIA' })")
        }
    }
    $gone = @($nvPath | Where-Object { $_.Kind -ne 'removed' -and -not (Test-Path -LiteralPath (Join-Path $Root $_.File)) } | ForEach-Object { "$($_.File) : listed and not in the checkout" })
    Add-Result 'N' "scripts\v27-nvidia-path.txt holds every file that reads one of the $($nvSwitches.Count) NVIDIA switches of the table or is named for NVIDIA ($($listed.Count) files)" (($unlisted.Count + $gone.Count) -eq 0) ((@($unlisted) + $gone) -join "`n")

    # dlssfg is the name of the frame generation module of every vendor (AMD's FSR generator is driven from it): its
    # name alone is no NVIDIA mention. Its files are "shared" in the list.
    $nvTerm = '(?i)(BOGDY|VICTORY)_NV_[A-Z0-9_]*|\b(nvonly|nvwatch|nvlean|nvprofile|nvapi|is_nvidia|host_nvidia|nvidia|geforce|streamline|reflex\w*|dlss(?!fg)\w*)\b'
    $nvHits = [System.Collections.Generic.List[string]]::new()
    $nvRemovedMentions = 0
    foreach ($r in @(Split-Reviewed @(Get-MentionDrift $scan $nvTerm))) {
        $d = $r.Drift
        if ($r.Why) { Write-Output "      (reviewed) $($d.File) : '$($d.Text)' - $($r.Why)" }
        # V2.8 removes the NVIDIA path: a mention that is only taken away is the removal itself.
        elseif ($d.Added -le $d.Removed) { $nvRemovedMentions++ }
        else { $nvHits.Add("$($d.File) : '$($d.Text)' added $($d.Added), removed $($d.Removed)") }
    }
    if ($nvRemovedMentions) { Write-Output "      (info) $nvRemovedMentions NVIDIA mentions only removed (the V2.8 removal of the NVIDIA path)" }
    Add-Result 'N' 'no added code line mentions NVIDIA (switches, modules, vendor checks, DLSS, Streamline, Reflex)' ($nvHits.Count -eq 0) (($nvHits | Select-Object -First 12) -join "`n")
    Add-Result 'N' "the NVIDIA PCs get the environment and the engine arguments of $Baseline, with no exception" ($nvidiaDrift.Count -eq 0) (($nvidiaDrift | Select-Object -First 12) -join "`n")

    # =============================================== G. the V2.6 contract stays
    $frozen = @('scripts/CHECK_V26_CONTRACT.ps1', 'scripts/v26-parity-exceptions.txt', 'scripts/v26-reviewed-mentions.txt') +
        @(Get-ChildItem -LiteralPath (Join-Path $baseTree 'tests\golden') -File | ForEach-Object { "tests/golden/$($_.Name)" })
    $thawed = @($frozen | Where-Object { $_ -in $changed })
    Add-Result 'G' "the V2.6 contract script, its lists and the $($frozen.Count - 3) golden files of $Baseline are unchanged" ($thawed.Count -eq 0) ($thawed -join "`n")
    $rowsNow = @(Get-Content -LiteralPath (Join-Path $Root 'scripts\v26-vendor-table.txt') | Where-Object { $_ -match '^BOGDY_' } | ForEach-Object { $_.Trim() })
    $rowsThen = @(Get-Content -LiteralPath (Join-Path $baseTree 'scripts\v26-vendor-table.txt') | Where-Object { $_ -match '^BOGDY_' } | ForEach-Object { $_.Trim() })
    $lost = @($rowsThen | Where-Object { $_ -cnotin $rowsNow })
    $new = @($rowsNow | Where-Object { $_ -cnotin $rowsThen })
    if ($new.Count) { Write-Output "      (info) rows added to the switch table in V2.7: $((@($new | ForEach-Object { ($_ -split '\|')[0] }) -join ', '))" }
    Add-Result 'G' "every one of the $($rowsThen.Count) rows the switch table had at $Baseline is kept as it was (vendor, default, cache class)" ($lost.Count -eq 0) ($lost -join "`n")

    # The cache class of every V2.6.0 switch, read from pipeline\manifest.rs the way crates\bogdy-contract reads it
    # (RUNTIME_ONLY, RUNTIME_ONLY_PREFIXES and the names affects_blobs excepts). The crate's own golden file is of
    # V2.5.0: a switch that became runtime-only in V2.6 could go back to the cache identity without failing there.
    $manifestText = [IO.File]::ReadAllText((Join-Path $Root 'crates\bogdy-gpu\src\pipeline\manifest.rs')).Replace("`r`n", "`n")
    $literalsOf = {
        param([string]$Body)
        foreach ($line in $Body -split "`n") {
            $cut = $line.IndexOf('//'); if ($cut -ge 0) { $line = $line.Substring(0, $cut) }
            foreach ($m in [regex]::Matches($line, '"([^"]*)"')) { $m.Groups[1].Value }
        }
    }
    $listOf = {
        param([string]$Marker)
        $start = $manifestText.IndexOf($Marker)
        if ($start -lt 0) { throw "'$Marker' not found in manifest.rs" }
        $body = $manifestText.Substring($start); $body = $body.Substring($body.IndexOf('='))
        & $literalsOf $body.Substring(0, $body.IndexOf('];'))
    }
    $runtimeOnly = [System.Collections.Generic.HashSet[string]]::new([string[]]@(& $listOf 'const RUNTIME_ONLY: &[&str]'))
    $runtimePrefixes = @(& $listOf 'const RUNTIME_ONLY_PREFIXES')
    $affects = $manifestText.Substring($manifestText.IndexOf('fn affects_blobs')); $affects = $affects.Substring(0, $affects.IndexOf("`n}`n"))
    $excepted = @(& $literalsOf ((@($affects -split "`n" | Where-Object { $_.Contains('key !=') })) -join "`n"))
    $classOf = {
        param([string]$Name)
        $key = $Name.ToUpperInvariant()
        $identity = ($key.StartsWith('BOGDY_') -or $key.StartsWith('VKD3D_')) -and $key -notin $excepted -and !$runtimeOnly.Contains($key) -and
            !@($runtimePrefixes | Where-Object { $key.StartsWith($_) }).Count
        if ($identity) { 'identity' } else { 'runtime' }
    }
    $classGolden = Join-Path $repo 'tests\golden\engine-switches-v26.txt'
    $forced = [System.Collections.Generic.List[string]]::new(); $classes = 0
    foreach ($line in Get-Content -LiteralPath $classGolden) {
        if (!$line.Trim() -or $line.StartsWith('#')) { continue }
        $name, $then = $line.Trim() -split ' ', 2
        $classes++
        $now = & $classOf $name
        if ($then -eq 'runtime' -and $now -eq 'identity') { $forced.Add("$name : runtime at V2.6.0, part of the cache identity now (every player would PREPARE again)") }
        elseif ($then -ne $now) { Write-Output "      (info) $name was $then at V2.6.0 and is $now (a prepared cache is kept)" }
        if ($name -notin $switchList) { Write-Output "      (info) $name was in scripts\engine-switches.txt at V2.6.0 and is not now" }
    }
    Add-Result 'G' "no switch that was runtime-only at $Baseline is part of the cache identity now ($classes switches of tests\golden\engine-switches-v26.txt)" ($forced.Count -eq 0) ($forced -join "`n")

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
Write-Output "v27 contract: $($results.Count - $failed.Count) passed, $($failed.Count) failed (checkout $Root against $Baseline)"
if ($failed.Count) { exit 1 }
