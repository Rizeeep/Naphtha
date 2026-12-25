# VIctory Bogdy V2.7: simulates adapter lists and checks the vendor ENV_AMD.ps1 chooses and the variables it sets.
# Each PC is started twice in a process of its own, with the same launcher switches (the launcher sends GPU_VENDOR=NVIDIA
# when a GeForce is present, else AMD): once with the V2.6.0 ENV_AMD.ps1 (git, -Baseline) and once with this one.
# - AMD and NVIDIA PCs: the vendor, every BOGDY_/VICTORY_ variable and the written settings.ini must be EQUAL to V2.6.0,
#   byte for byte, but for the two changes of V2.7, each accepted only as it is meant:
#   1. (withdrawn: BOGDY_FSR_FG_PACING_TUNING stays '1' on every start, as in V2.6.0.)
#   2. The first install's settings.ini on an AMD card of under 11 GiB of its own, or integrated graphics: only the
#      lines of ray_tracing, tex_lod_scale_global, texture_detail and frame_generation, and only with the values of the
#      PC's tier written in the table below (not taken from ENV_AMD.ps1). 11 GiB or more, an unknown size, NVIDIA and
#      Intel: the same bytes.
#   3. The V2.7 package defaults the user tested in run M (18-12-2026) on a PC that gets the AMD values, with the frame
#      generation trio (BOGDY_FSR_FG_PROXY 0 -> 1, BOGDY_FSR_HUDLESS, BOGDY_FSR_FG_PROXY_HUDLESS) on an RX 9000 only.
# - AMD and NVIDIA requests with no adapter to go by (a VM's Basic Render only, nothing listed): the request is kept.
# - Intel PCs: the vendor must be INTEL and no AMD-only value may be set.
# - V2.8 hybrid PCs (an AMD adapter, a Ryzen's own graphics, beside another maker's card): the engine runs on the AMD card
#   (vendor.rs amd_verdict), so the vendor must be AMD and every BOGDY_/VICTORY_ variable and the written settings.ini must
#   be EQUAL to those of the same PC with its AMD adapters alone (the AMD values, BOGDY_GPU_VENDOR AMD or unset), also with
#   VICTORY_NV_SAFE_VRAM=1 and the launcher's request for the other card.
# Nothing is started and the engine is not touched. Runs on Windows with PowerShell 7 and git.
[CmdletBinding()]
param([string]$Baseline = '15b36804', [string]$Child)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

if ($Child) {
    $spec = Get-Content -LiteralPath $Child -Raw | ConvertFrom-Json
    foreach ($item in @(Get-ChildItem env:BOGDY_*, env:VICTORY_* -ErrorAction SilentlyContinue)) { Remove-Item "env:$($item.Name)" }
    foreach ($p in $spec.env.PSObject.Properties) { Set-Item "env:$($p.Name)" $p.Value }
    $global:spec = $spec
    function Get-CimInstance {
        [CmdletBinding()] param([Parameter(Position = 0)][string]$ClassName)
        if ($ClassName -eq 'Win32_ComputerSystem') { return [pscustomobject]@{ TotalPhysicalMemory = [long]$global:spec.ram } }
        foreach ($gpu in $global:spec.gpus.Split(';')) {
            if (-not $gpu) { continue }
            $id, $name = $gpu.Split('|', 2)
            $pnp = if ($id -eq 'ROOT') { 'ROOT\BASICDISPLAY\0000' } else { "PCI\VEN_$($id.ToUpperInvariant())&DEV_0000" }
            [pscustomobject]@{ PNPDeviceID = $pnp; Name = $name; CurrentVerticalResolution = 1440 }
        }
    }
    function Get-ItemPropertyValue { [CmdletBinding()] param($LiteralPath, $Name) [long]$global:spec.vram }
    function Get-ChildItem {
        [CmdletBinding()] param([Parameter(Position = 0)]$LiteralPath, $Path, [switch]$Directory)
        if ("$LiteralPath" -like 'HKLM:*') { return [pscustomobject]@{ PSPath = 'fake' } }
        Microsoft.PowerShell.Management\Get-ChildItem @PSBoundParameters
    }
    . (Join-Path $spec.scripts 'ENV_AMD.ps1')
    $vendor = Set-BogdyEngineEnvironment -Root $spec.root -Cache $spec.cache -Data $spec.data -GameDirectory $spec.root 6>$null
    $seen = [ordered]@{}
    foreach ($item in @(Microsoft.PowerShell.Management\Get-ChildItem env:BOGDY_*, env:VICTORY_* | Sort-Object Name)) { $seen[$item.Name] = $item.Value }
    $ini = Join-Path $spec.data '7952987A\settings.ini'
    # The file as it is, byte for byte (Latin-1 keeps every byte through the JSON).
    $text = if (Test-Path -LiteralPath $ini) { [Text.Encoding]::Latin1.GetString([IO.File]::ReadAllBytes($ini)) } else { '' }
    Write-Output "@@VENDOR@@$(@{ vendor = "$($vendor | Select-Object -Last 1)"; env = $seen; ini = $text } | ConvertTo-Json -Compress -Depth 4)"
    exit 0
}

$root = Split-Path -Parent $PSScriptRoot
$work = Join-Path ([IO.Path]::GetTempPath()) "gpu-vendor-check-$PID"
$null = New-Item -ItemType Directory -Force $work
try {
    # The V2.6.0 scripts folder: this one with ENV_AMD.ps1 from git.
    $oldScripts = Join-Path $work 'old-scripts'
    Copy-Item -LiteralPath $PSScriptRoot -Destination $oldScripts -Recurse
    $oldText = git -C $root show "${Baseline}:scripts/ENV_AMD.ps1"
    if ($LASTEXITCODE -ne 0) { throw "git show ${Baseline}:scripts/ENV_AMD.ps1 failed" }
    [IO.File]::WriteAllText((Join-Path $oldScripts 'ENV_AMD.ps1'), ($oldText -join "`n") + "`n", [Text.UTF8Encoding]::new($false))

    $gb = 1GB
    $rx = '1002|AMD Radeon RX 9060 XT'; $rx7 = '1002|AMD Radeon RX 7800 XT'
    $ryzen = '1002|AMD Radeon(TM) Graphics'
    $gf = '10de|NVIDIA GeForce RTX 4070'; $gf4060 = '10de|NVIDIA GeForce RTX 4060 Laptop GPU'
    $arc = '8086|Intel(R) Arc(TM) B580 Graphics'; $arcA = '8086|Intel(R) Arc(TM) A770 Graphics'
    $uhd = '8086|Intel(R) UHD Graphics 770'; $iris = '8086|Intel(R) Iris(R) Xe Graphics'
    $basic = 'ROOT|Microsoft Basic Render Driver'
    # V2.7's first-install tiers, written out here on their own: ray_tracing, tex_lod_scale_global, texture_detail, frame_generation.
    $t4 = 'off', 'default', '1 level down', 'off'; $t6 = 'off', 'default', 'default', 'off'
    $t8 = 'lite', 'default', 'default', 'off'; $t10 = 'full', 'default', 'default', '2x'
    # name, adapters, vram GiB, expected vendor, kind (parity: AMD/NVIDIA equal to V2.6.0; intel: the rules for non-AMD), launcher
    # vendor ('' = as the launcher would send), the tier's four values where the first install's settings.ini may differ.
    $pcs = @(
        ,@('AMD only (RX 9060 XT 16 GB)', $rx, 16, 'AMD', 'parity')
        ,@('AMD only (RX 7800 XT 16 GB, RAM 32)', $rx7, 16, 'AMD', 'parity')
        ,@('AMD 24 GB (RX 7900 XTX)', '1002|AMD Radeon RX 7900 XTX', 24, 'AMD', 'parity')
        ,@('AMD exactly 15 GiB', $rx, 15, 'AMD', 'parity')
        ,@('AMD just under 15 GiB', '1002|AMD Radeon RX 6800', 14.99, 'AMD', 'parity')
        ,@('AMD 12 GB as it reports (12282 MiB)', '1002|AMD Radeon RX 6700 XT', (12282 / 1024), 'AMD', 'parity')
        ,@('AMD exactly 11 GiB', '1002|AMD Radeon RX 6700 XT', 11, 'AMD', 'parity')
        ,@('AMD just under 11 GiB', '1002|AMD Radeon RX 6700', 10.99, 'AMD', 'parity', '', $t10)
        ,@('AMD 10 GB (RX 6700)', '1002|AMD Radeon RX 6700', 10, 'AMD', 'parity', '', $t10)
        ,@('AMD just above 8.5 GiB', '1002|AMD Radeon RX 6650 XT', 8.51, 'AMD', 'parity', '', $t10)
        ,@('AMD exactly 8.5 GiB', '1002|AMD Radeon RX 6650 XT', 8.5, 'AMD', 'parity', '', $t8)
        ,@('AMD only, 8 GB card', '1002|AMD Radeon RX 7600', 8, 'AMD', 'parity', '', $t8)
        ,@('AMD 8 GB, RX 480 as its driver names it', '1002|Radeon (TM) RX 480 Graphics', 8, 'AMD', 'parity', '', $t8)
        ,@('AMD just above 6.5 GiB', '1002|AMD Radeon RX 6600M', 6.51, 'AMD', 'parity', '', $t8)
        ,@('AMD exactly 6.5 GiB', '1002|AMD Radeon RX 6600M', 6.5, 'AMD', 'parity', '', $t6)
        ,@('AMD 6 GB (RX 6600M)', '1002|AMD Radeon RX 6600M', 6, 'AMD', 'parity', '', $t6)
        ,@('AMD just above 4.5 GiB', '1002|AMD Radeon RX 6500 XT', 4.51, 'AMD', 'parity', '', $t6)
        ,@('AMD exactly 4.5 GiB', '1002|AMD Radeon RX 6500 XT', 4.5, 'AMD', 'parity', '', $t4)
        ,@('AMD 4 GB (RX 6500 XT)', '1002|AMD Radeon RX 6500 XT', 4, 'AMD', 'parity', '', $t4)
        ,@('AMD 2 GB card by its name (RX 6300)', '1002|AMD Radeon RX 6300', 2, 'AMD', 'parity', '', $t4)
        ,@('AMD Ryzen iGPU only', $ryzen, 2, 'AMD', 'parity', '', $t4)
        ,@('AMD Radeon 8060S, 8 GiB reserve', '1002|AMD Radeon(TM) 8060S Graphics', 8, 'AMD', 'parity', '', $t4)
        ,@('AMD Radeon 780M, 16 GiB reserve', '1002|AMD Radeon 780M', 16, 'AMD', 'parity', '', $t4)
        ,@('AMD Radeon 890M, size unknown', '1002|AMD Radeon(TM) 890M Graphics', 0, 'AMD', 'parity', '', $t4)
        ,@('AMD adapter without a name, 1 GiB', '1002|AMD Display Adapter', 1, 'AMD', 'parity', '', $t4)
        ,@('AMD RX 9060 XT, size unknown', $rx, 0, 'AMD', 'parity')
        ,@('Ryzen iGPU + Radeon RX 7600 (8 GB)', "$ryzen;1002|AMD Radeon RX 7600", 8, 'AMD', 'parity', '', $t8)
        ,@('NVIDIA 6 GB (RTX 4050)', '10de|NVIDIA GeForce RTX 4050 Laptop GPU', 6, 'NVIDIA', 'parity')
        ,@('NVIDIA 4 GB (GTX 1650)', '10de|NVIDIA GeForce GTX 1650', 4, 'NVIDIA', 'parity')
        ,@('NVIDIA only (RTX 4070)', $gf, 12, 'NVIDIA', 'parity')
        ,@('Ryzen iGPU + RTX 4070 (hybrid: AMD runs)', "$ryzen;$gf", 12, 'AMD', 'hybrid')
        ,@('Radeon 780M + RTX 4060 Laptop (hybrid)', "1002|AMD Radeon 780M;$gf4060", 8, 'AMD', 'hybrid')
        ,@('Ryzen iGPU + Arc B580 (hybrid: AMD runs)', "$ryzen;$arc", 12, 'AMD', 'hybrid')
        ,@('Radeon 890M + Arc A770, no request (hybrid)', "1002|AMD Radeon(TM) 890M Graphics;$arcA", 16, 'AMD', 'hybrid', 'NONE')
        ,@('Ryzen iGPU + Arc + RTX 4070 (hybrid)', "$ryzen;$arc;$gf", 12, 'AMD', 'hybrid')
        ,@('Intel iGPU + NVIDIA', "$uhd;$gf", 12, 'NVIDIA', 'parity')
        ,@('Intel iGPU + Radeon RX', "$uhd;$rx", 16, 'AMD', 'parity')
        ,@('Radeon RX + Intel Arc', "$rx;$arc", 16, 'AMD', 'parity')
        ,@('Arc + NVIDIA', "$arc;$gf", 12, 'NVIDIA', 'parity')
        ,@('Ryzen iGPU + Intel UHD', "$ryzen;$uhd", 2, 'AMD', 'parity', '', $t4)
        ,@('Intel Arc B580 only', $arc, 12, 'INTEL', 'intel')
        ,@('Intel Arc A770 only', $arcA, 16, 'INTEL', 'intel')
        ,@('Intel iGPU only (UHD 770)', $uhd, 1, 'INTEL', 'intel')
        ,@('Intel iGPU only (Iris Xe)', $iris, 1, 'INTEL', 'intel')
        ,@('VM / Microsoft Basic Render only (launcher sends AMD)', $basic, 0, 'AMD', 'parity')
        # V2.8: GPU_VENDOR=NVIDIA (launcher 2.0.0 or older) is retired and no longer taken: nothing is set.
        ,@('VM / Basic Render only (old launcher sends NVIDIA)', $basic, 0, 'OTHER', 'other', 'NVIDIA')
        ,@('No adapter listed (launcher sends AMD)', '', 0, 'AMD', 'parity')
        ,@('No adapter listed (old launcher sends NVIDIA)', '', 0, 'OTHER', 'other', 'NVIDIA')
        ,@('VM / Basic Render only, no launcher request', $basic, 0, 'OTHER', 'other', 'NONE')
        ,@('Basic Render + Intel iGPU', "$basic;$uhd", 1, 'INTEL', 'intel')
    )
    $amdOnly = 'BOGDY_HOST_MAX_WAVE', 'BOGDY_THIN_BOOST', 'BOGDY_FEED_QUEUES', 'BOGDY_CORE_THREADS', 'BOGDY_VRAM_TARGET_PCT', 'BOGDY_KEPT_MIPS_MB',
        'BOGDY_PIPELINE_FAMILY', 'BOGDY_FSR_FG_PROXY', 'BOGDY_RT_PRESET', 'BOGDY_KEEP_DRAWN_PIPELINES', 'BOGDY_SUBRENDER_WORKERS'
    $pwsh = (Get-Process -Id $PID).Path
    $failed = 0; $n = 0
    function Invoke-Start([string]$Scripts, [string]$Tag, [string]$Gpus, [double]$VramGb, [string]$SwitchSet, [string]$Launcher = '', [hashtable]$Extra = @{}) {
        $data = Join-Path $work "data-$n"; $cacheDir = Join-Path $work "cache-$n"; $game = Join-Path $work 'game'
        Remove-Item -LiteralPath $data, $cacheDir -Recurse -Force -ErrorAction SilentlyContinue
        $null = New-Item -ItemType Directory -Force $data, $cacheDir, $game
        # Launcher 2.1.0 on sends GPU_VENDOR=AMD only (V2.8 scripts take no other value).
        $launcherVendor = if ($Launcher) { $Launcher } else { 'AMD' }
        $env = [ordered]@{ VICTORY_LAUNCHER_SWITCHES = "GPU_VENDOR=$launcherVendor;RT=off;RESOLUTION=2560x1440" }
        if ($Launcher -eq 'NONE') { $env = [ordered]@{ VICTORY_LAUNCHER_SWITCHES = 'RT=off;RESOLUTION=2560x1440' } }
        if ($SwitchSet -eq 'plain') { $env = [ordered]@{} }
        foreach ($k in $Extra.Keys) { $env[$k] = $Extra[$k] }
        $spec = @{ scripts = $Scripts; root = $game; cache = $cacheDir; data = $data; gpus = $Gpus; vram = [long]($VramGb * $gb); ram = 32 * $gb; env = $env }
        $file = Join-Path $work "spec-$Tag-$n.json"
        $spec | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath $file
        $out = & $pwsh -NoProfile -File $PSCommandPath -Child $file 2>&1
        $line = @($out | Where-Object { "$_" -like '@@VENDOR@@*' }) | Select-Object -First 1
        if (-not $line) { throw "no result for $Tag / ${Gpus}:`n$($out -join "`n")" }
        ("$line" -replace '^@@VENDOR@@', '') | ConvertFrom-Json -AsHashtable
    }
    foreach ($pc in $pcs) {
        $name, $gpus, $vram, $expected, $kind, $launcher, $tier = $pc
        $n++
        $problems = @()
        $new = Invoke-Start $PSScriptRoot 'new' $gpus $vram 'launcher' $launcher
        $old = Invoke-Start $oldScripts 'old' $gpus $vram 'launcher' $launcher
        if ($new.vendor -ne $expected) { $problems += "vendor $($new.vendor), expected $expected" }
        if ($kind -eq 'parity') {
            if ($old.vendor -ne $new.vendor) { $problems += "V2.6.0 chose $($old.vendor)" }
            $keys = @($old.env.Keys) + @($new.env.Keys) | Sort-Object -Unique
            # V2.7 change 3 (user-tested 18-12-2026 run M, the package defaults by the user's order): on a PC that gets the
            # AMD values, these names unset at V2.6.0 and exactly these values now; on an AMD adapter named RX 9000 (RDNA 4)
            # also the frame generation trio, BOGDY_FSR_FG_PROXY from '0' to 'auto' (V3.1, #460: the engine's own pick, AMD's
            # swap chain unless the Bogdy generator is chosen; '1' in V2.7). Written here, not taken from ENV_AMD.ps1.
            $runM = [ordered]@{}
            if ($new.vendor -eq 'AMD') {
                $runM = [ordered]@{ BOGDY_EMPTY_LIST_FAST = '1'; BOGDY_HIRES_SLEEP = '1'; BOGDY_CONST_BARRIER_MERGE = '1'; BOGDY_IDLE_SCRATCH_FREE = '1'
                    BOGDY_EMPTY_HEAP_RELEASE_S = '10'; BOGDY_AMD_KEPT_GHOSTS = '1'; BOGDY_CARD_HEAP_AHEAD = '1'; BOGDY_ASYNC_SAVES = '1'; BOGDY_RETIRE_HOLD = '1' }
                $amdNames = @($gpus.Split(';') | Where-Object { $_ -like '1002|*' } | ForEach-Object { $_.Substring(5) }) -join ' '
                if ($amdNames -match 'RX\s*9\d{3}') { $runM['BOGDY_FSR_HUDLESS'] = '1'; $runM['BOGDY_FSR_FG_PROXY_HUDLESS'] = '1'; $runM['BOGDY_FSR_FG_PROXY'] = 'auto' }
            }
            foreach ($k in $keys) {
                if ($old.env.ContainsKey($k) -and $new.env.ContainsKey($k) -and $old.env[$k] -ceq $new.env[$k]) { continue }
                # V2.8: the scripts no longer set BOGDY_PROMPTS=auto (it overrode bindings.ini's "Prompts ="); unset, the
                # engine's own default is the same auto.
                if ($k -eq 'BOGDY_PROMPTS' -and $old.env[$k] -ceq 'auto' -and -not $new.env.ContainsKey($k)) { continue }
                $then = if ($k -eq 'BOGDY_FSR_FG_PROXY') { '0' } else { $null }
                if ($runM.Contains($k) -and $new.env.ContainsKey($k) -and $new.env[$k] -ceq $runM[$k] -and
                    $(if ($null -eq $then) { -not $old.env.ContainsKey($k) } else { $old.env[$k] -ceq $then })) { continue }
                $problems += "$k : V2.6.0 '$($old.env[$k])' now '$($new.env[$k])'"
            }
            foreach ($k in $runM.Keys) { if ($new.env[$k] -cne $runM[$k]) { $problems += "V2.7 run M default $k : expected '$($runM[$k])', found '$($new.env[$k])'" } }
            # V2.7 change 2: without a tier in the table the file is the same bytes; with one, V2.6.0's file with the tier's
            # four lines and nothing else.
            $want = $old.ini
            if ($tier) {
                $i = 0
                foreach ($key in 'ray_tracing', 'tex_lod_scale_global', 'texture_detail', 'frame_generation') {
                    $line = [regex]::new("(?m)^$key = [^\r\n]+")
                    if ($line.Matches($want).Count -ne 1) { $problems += "V2.6.0's settings.ini has not exactly one line of $key" }
                    $want = $line.Replace($want, "$key = $($tier[$i])"); $i++
                }
                if ($want -ceq $old.ini) { $problems += 'the tier in the table is the template itself: no difference to check' }
            }
            if ($new.ini -cne $want) {
                $a = $want -split "`n"; $b = $new.ini -split "`n"
                $lines = @(for ($j = 0; $j -lt [Math]::Max($a.Count, $b.Count); $j++) {
                    $x = if ($j -lt $a.Count) { $a[$j].TrimEnd() } else { '(no line)' }; $y = if ($j -lt $b.Count) { $b[$j].TrimEnd() } else { '(no line)' }
                    if ($x -cne $y) { "line $($j + 1): expected '$x', found '$y'" }
                })
                $problems += "settings.ini is not $(if ($tier) { "V2.6.0's with the tier's four lines" } else { "V2.6.0's, byte for byte" }): $(($lines | Select-Object -First 6) -join '; ')"
            }
        }
        elseif ($kind -eq 'hybrid') {
            # V2.8: the same PC with its AMD adapters alone is the reference (the launcher's request then AMD, or none).
            $alone = @($gpus.Split(';') | Where-Object { $_ -like '1002|*' }) -join ';'
            $aloneLauncher = if ($launcher -eq 'NONE') { 'NONE' } else { 'AMD' }
            foreach ($extra in @(@{}, @{ VICTORY_NV_SAFE_VRAM = '1' })) {
                $tag = if ($extra.Count) { ' (with the safe VRAM opt-in)' } else { '' }
                $hyb = if ($extra.Count) { Invoke-Start $PSScriptRoot 'hybrid' $gpus $vram 'launcher' $launcher $extra } else { $new }
                $ref = Invoke-Start $PSScriptRoot 'alone' $alone $vram 'launcher' $aloneLauncher $extra
                if ($hyb.vendor -ne 'AMD') { $problems += "vendor $($hyb.vendor)$tag, expected AMD" }
                # The launcher's switches are the input (its request for the other card), not a result.
                foreach ($k in @($ref.env.Keys) + @($hyb.env.Keys) | Where-Object { $_ -ne 'VICTORY_LAUNCHER_SWITCHES' } | Sort-Object -Unique) {
                    if ($ref.env.ContainsKey($k) -and $hyb.env.ContainsKey($k) -and $ref.env[$k] -ceq $hyb.env[$k]) { continue }
                    $problems += "$k$tag : AMD adapters alone '$($ref.env[$k])', hybrid '$($hyb.env[$k])'"
                }
                if ($hyb.ini -cne $ref.ini) { $problems += "settings.ini$tag is not that of the AMD adapters alone" }
                foreach ($k in 'BOGDY_HOST_MAX_WAVE', 'BOGDY_FEED_QUEUES') { if (-not $hyb.env.ContainsKey($k)) { $problems += "AMD value $k missing$tag" } }
                if ($hyb.env['BOGDY_GPU_VENDOR'] -notin $null, 'AMD') { $problems += "BOGDY_GPU_VENDOR=$($hyb.env['BOGDY_GPU_VENDOR'])$tag" }
                if ($hyb.env.ContainsKey('BOGDY_VRAM_GUARD')) { $problems += "BOGDY_VRAM_GUARD=$($hyb.env['BOGDY_VRAM_GUARD'])$tag set" }
            }
        }
        else {
            foreach ($k in $amdOnly) { if ($new.env.ContainsKey($k)) { $problems += "AMD-only $k=$($new.env[$k]) set" } }
            if ($new.env['BOGDY_RT'] -eq 'hardware') { $problems += 'BOGDY_RT forced to hardware' }
            if ($kind -eq 'intel' -and $new.env['BOGDY_GPU_VENDOR'] -ne 'INTEL') { $problems += "BOGDY_GPU_VENDOR=$($new.env['BOGDY_GPU_VENDOR']), expected INTEL" }
            if ($kind -eq 'other' -and $new.env.ContainsKey('BOGDY_GPU_VENDOR')) { $problems += "BOGDY_GPU_VENDOR=$($new.env['BOGDY_GPU_VENDOR']) left set" }
        }
        $line = "{0,-4} {1,-40} V2.6.0={2,-6} now={3,-6} BOGDY_RT={4,-8} vars old/new={5}/{6} settings.ini {7}" -f $(if ($problems) { 'FAIL' } else { 'ok' }), $name, $old.vendor, $new.vendor, $(if ($new.env.ContainsKey('BOGDY_RT')) { $new.env['BOGDY_RT'] } else { '-' }), $old.env.Count, $new.env.Count, $(if ($kind -eq 'hybrid') { 'as the AMD adapters alone' } elseif ($kind -ne 'parity') { 'not compared' } elseif ($tier) { "tier: $($tier -join ' / ')" } else { 'same bytes' })
        Write-Host $line
        foreach ($p in $problems) { Write-Host "       $p" }
        if ($problems) { $failed++ }
    }
    Write-Host "$($pcs.Count) simulated PCs, $failed failed."
    if ($failed) { exit 1 }
}
finally { Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue }
