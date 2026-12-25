# VIctory Bogdy: the Linux start scripts (linux\) are a port of ENV_AMD.ps1, PLAY_AMD.ps1, PREPARE_AMD.ps1 and START_CHECKS_AMD.ps1.
# This check keeps the two from drifting apart. Runs on Windows with PowerShell 7 and Git Bash:
#  1. Behaviour: the real PLAY_AMD.ps1 / PREPARE_AMD.ps1 (nothing is started) and linux\env_amd.sh get the same
#     simulated PCs, variables and settings files; the BOGDY_/VICTORY_ environment, the engine's arguments and
#     the written settings.ini must be equal.
#  2. Names: every BOGDY_/VICTORY_ variable and launcher key of the Windows scripts is in linux\, or listed
#     below as Windows-only with its reason.
#  3. Fingerprint: the code lines of the Windows scripts, as of the last port (linux\windows-scripts.sha256).
#     After changing them: port the change to linux\, then run this with -Update.
# Not checked: anything under Wine or Proton (hardware detection, paths, the runner).
[CmdletBinding()]
param([switch]$Update, [string]$Child, [string]$Only)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

if ($Child) {
    # One simulated Windows start, in a process of its own (DOTNET_PROCESSOR_COUNT).
    $spec = Get-Content -LiteralPath $Child -Raw | ConvertFrom-Json
    foreach ($item in @(Get-ChildItem env:BOGDY_*, env:VICTORY_* -ErrorAction SilentlyContinue)) { Remove-Item "env:$($item.Name)" }
    foreach ($p in $spec.env.PSObject.Properties) { Set-Item "env:$($p.Name)" $p.Value }
    $global:spec = $spec
    $global:captured = $null
    function Get-CimInstance {
        [CmdletBinding()] param([Parameter(Position = 0)][string]$ClassName)
        if ($ClassName -eq 'Win32_ComputerSystem') { return [pscustomobject]@{ TotalPhysicalMemory = [long]$global:spec.ram } }
        foreach ($gpu in $global:spec.gpus.Split(';')) {
            if (-not $gpu) { continue }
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
    # The launcher passes its texture profile to PLAY_AMD.ps1 as an argument too.
    if ($spec.mode -eq 'play' -and $spec.env.PSObject.Properties['VICTORY_TEXTURE_PROFILE']) { $arguments.TextureProfile = $spec.env.VICTORY_TEXTURE_PROFILE }
    if ($spec.mode -eq 'play' -and $spec.experiment) { $arguments.Experiment = $spec.experiment }
    & $script @arguments
    if (!$global:captured) { throw 'the script did not reach the engine start' }
    Write-Output "@@PARITY@@$($global:captured | ConvertTo-Json -Compress -Depth 4 -EscapeHandling EscapeNonAscii)"
    exit 0
}

$root = Split-Path -Parent $PSScriptRoot
$linux = Join-Path $root 'linux'
$problems = [System.Collections.Generic.List[string]]::new()
$windows = 'ENV_AMD.ps1', 'PLAY_AMD.ps1', 'PREPARE_AMD.ps1', 'START_CHECKS_AMD.ps1', 'START_PACKAGE.cmd'

function Get-CodeText([string]$Name) {
    $comment = if ($Name -like '*.cmd') { '^\s*rem\b' } else { '^\s*#' }
    (@(Get-Content -LiteralPath (Join-Path $PSScriptRoot $Name)) | Where-Object { $_.Trim() -and $_ -notmatch $comment } |
        ForEach-Object { $_.TrimEnd() }) -join "`n"
}

# 3. Fingerprint.
$record = Join-Path $linux 'windows-scripts.sha256'
$now = @(foreach ($name in $windows) {
    $bytes = [Text.Encoding]::UTF8.GetBytes((Get-CodeText $name))
    "$([Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($bytes)).ToLowerInvariant())  $name"
})
if ($Update) { [IO.File]::WriteAllText($record, (($now -join "`n") + "`n")) }
elseif (!(Test-Path -LiteralPath $record)) { $problems.Add('linux\windows-scripts.sha256 is missing: run with -Update') }
else {
    $old = @(Get-Content -LiteralPath $record)
    foreach ($line in $now) {
        if ($line -notin $old) { $problems.Add("$(($line -split '\s+')[1]) changed since the Linux port: port it to linux\, then run CHECK_LINUX_PARITY.ps1 -Update") }
    }
}

# 2. Names.
$windowsOnly = @{
    'BOGDY_D3D12_DRED'            = 'device-removed data: vkd3d-proton has only stubs'
    'BOGDY_LOG'                   = 'PLAY_AMD -TextureLevelsLog / -MemoryLog: set by hand'
    'BOGDY_DENORMALS'             = 'PLAY_AMD -FlushDenormals: set BOGDY_DENORMALS by hand'
    'BOGDY_ARENA_KEEP'            = 'PLAY_AMD -Experiment: set by hand'
    'BOGDY_NO_SPEED_DROP'         = 'PLAY_AMD -Experiment: set by hand'
    'BOGDY_AMD_VRAM_PCT'          = 'PLAY_AMD -Experiment hang-retreat: set BOGDY_AMD_VRAM_PCT by hand'
    'VICTORY_FORCE_VRAM_TARGET'   = 'PLAY_AMD -Experiment hang-retreat: set BOGDY_AMD_VRAM_PCT by hand'
    'VICTORY_PWSH'                = 'START_PACKAGE.cmd hands the resolved pwsh.exe to the Windows engine (Discord helper); Linux has no PowerShell 7 to find'
}
$shell = (Get-ChildItem -LiteralPath $linux -Filter *.sh | ForEach-Object { Get-Content -LiteralPath $_.FullName -Raw }) -join "`n"
$codeText = ($windows | ForEach-Object { Get-CodeText $_ }) -join "`n"
foreach ($name in ([regex]::Matches($codeText, '(?<![A-Za-z])(BOGDY|VICTORY)_[A-Z0-9_]*[A-Z0-9]') | ForEach-Object Value | Sort-Object -Unique)) {
    if ($shell -notmatch "\b$name\b" -and !$windowsOnly.ContainsKey($name)) { $problems.Add("$name is in the Windows scripts and not in linux\") }
}
$envText = Get-CodeText 'ENV_AMD.ps1'
$keys = @(
    foreach ($m in [regex]::Matches($envText, '\$k -in @\(([^)]*)\)')) { foreach ($q in [regex]::Matches($m.Groups[1].Value, "'([A-Z0-9_]+)'")) { $q.Groups[1].Value } }
    foreach ($m in [regex]::Matches($envText, "\`$k -eq '([A-Z0-9_]+)'")) { $m.Groups[1].Value }
) | Sort-Object -Unique
if (!$keys) { throw 'Cannot parse the launcher keys' }
$portText = Get-Content -LiteralPath (Join-Path $linux 'env_amd.sh') -Raw
foreach ($k in $keys) { if ($portText -notmatch "(?m)^\s*([A-Z0-9_]+\|)*$k(\|[A-Z0-9_]+)*\)") { $problems.Add("launcher key $k has no case in linux\env_amd.sh") } }

# 1. Behaviour.
$git = (Get-Command git -ErrorAction Stop).Source
$bash = @((Join-Path (Split-Path (Split-Path $git)) 'bin\bash.exe'), (Join-Path (Split-Path (Split-Path (Split-Path $git))) 'bin\bash.exe'),
    "$env:ProgramFiles\Git\bin\bash.exe") | Where-Object { Test-Path -LiteralPath $_ } | Select-Object -First 1
if (!$bash) { throw 'Git Bash not found (bin\bash.exe of Git for Windows)' }
$pwsh = (Get-Process -Id $PID).Path

$gb = 1GB
$xt = '1002|AMD Radeon RX 9060 XT'
$saved = "[video]`r`nresolution = 1920x1080`r`nanisotropy = default`r`ntex_lod_scale_global = default`r`nhost_ray_tracing = off`r`npicture_mode = series-s`r`nultrawide = On`r`n"
$picked = "resolution = 3440x1440`nresolution_picked = 1080p-to-1440p`nanisotropy = 8x`npicture_mode = series-x`n"
$allKeys = 'XESS_FG=1;FRAME_GENERATOR=fsr;HDR=0;RT=hardware;UPSCALER_SCALE=quality;FRAME_GENERATION=2x;GPU_VENDOR=AMD;MFG_UNLOCKER=1;' +
    'VEHICLE_AUTO_CENTER=OFF;REVERB_BYPASS=1;ULTRAWIDE=on;STREAM_BUDGET_MB=3000;CARD_BUDGET_MB=9000;VRAM_TARGET_PCT=80;AMD_VRAM_PCT=75;' +
    'KEPT_MIPS_MB=1500;DSTORAGE_WORKERS=6;INFLATE_CACHE_MB=512;VRAM_GUARD=0;RT=bad value;UNKNOWN=1;noequals'
# A complete settings.ini as the scripts write it, with a player's own choices in it.
$template = [IO.File]::ReadAllText((Join-Path $PSScriptRoot 'default-settings.ini'))
$full = $template -replace '(?m)^resolution = [^\r\n]+', 'resolution = 1920x1080' -replace '(?m)^anisotropy = [^\r\n]+', 'anisotropy = 8x' `
    -replace '(?m)^fsr_hudless = [^\r\n]+', 'fsr_hudless = off'
# As a release older than the resolution row wrote it: complete but for that row.
$oldFull = $template -replace '(?m)^resolution = [^\r\n]+\r?\n', ''
# Names outside ASCII, as Windows user names have them: Spanish, French and Russian letters.
$accents = "Jos$([char]0xE9) $([char]0xD1)u$([char]0xF1)ez, Fran$([char]0xE7)ois, $([char]0x42E)$([char]0x440)$([char]0x438)$([char]0x439)"
# Complete, but from before the tested settings: rows still at 'default' and no marker.
$untested = $template -replace '(?m)^(anisotropy|tex_lod_scale_global) = [^\r\n]+', '$1 = default'
$scenarios = @(
    @{ name = 'first run, 16 GB Radeon'; gpus = $xt; vram = 16 * $gb; ram = 32 * $gb; cpus = 12; height = 1440 }
    @{ name = 'first run, 8 GB, 1080p'; gpus = '1002|AMD Radeon RX 7600'; vram = 8 * $gb; ram = 16 * $gb; cpus = 16; height = 1080 }
    @{ name = 'first run, 8 GB, 64 GB RAM'; gpus = '1002|AMD Radeon RX 7600'; vram = 8 * $gb; ram = 64 * $gb; cpus = 16; height = 1080 }
    @{ name = 'first run, exactly 8.5 GiB, 64 GB RAM'; gpus = '1002|AMD Radeon RX 6650 XT'; vram = [long](8.5 * $gb); ram = 64 * $gb; cpus = 16; height = 1080 }
    @{ name = 'first run, just above 8.5 GiB, 64 GB RAM'; gpus = '1002|AMD Radeon RX 6650 XT'; vram = [long](8.5 * $gb) + 1; ram = 64 * $gb; cpus = 16; height = 1080 }
    @{ name = 'VRAM saving off, 8 GB, 64 GB RAM'; gpus = '1002|AMD Radeon RX 7600'; vram = 8 * $gb; ram = 64 * $gb; cpus = 16; height = 1080
        env = @{ VICTORY_VRAM_SAVING = '0' } }
    @{ name = 'first run, 10 GB, 64 GB RAM'; gpus = '1002|AMD Radeon RX 6700'; vram = 10 * $gb; ram = 64 * $gb; cpus = 16; height = 1440 }
    @{ name = 'first run, 12 GB, 64 GB RAM'; gpus = '1002|AMD Radeon RX 6700 XT'; vram = 12 * $gb; ram = 64 * $gb; cpus = 16; height = 1440 }
    @{ name = 'first run, 6 GB RDNA 1'; gpus = '1002|AMD Radeon RX 5600 XT'; vram = 6 * $gb; ram = 8 * $gb; cpus = 8; height = 1080 }
    # V2.7: the first install's settings go by the card's own memory (Get-BogdyFirstInstallPlan / bogdy_first_install_plan).
    @{ name = 'first run, 4 GiB'; gpus = '1002|AMD Radeon RX 6500 XT'; vram = 4 * $gb; ram = 16 * $gb; cpus = 8; height = 1080 }
    @{ name = 'first run, exactly 4.5 GiB'; gpus = '1002|AMD Radeon RX 6500 XT'; vram = [long](4.5 * $gb); ram = 16 * $gb; cpus = 8; height = 1080 }
    @{ name = 'first run, 6 GiB RDNA 2'; gpus = '1002|AMD Radeon RX 6600M'; vram = 6 * $gb; ram = 16 * $gb; cpus = 12; height = 1080 }
    @{ name = 'first run, exactly 6.5 GiB'; gpus = '1002|AMD Radeon RX 6600M'; vram = [long](6.5 * $gb); ram = 16 * $gb; cpus = 12; height = 1080 }
    @{ name = 'first run, just under 11 GiB'; gpus = '1002|AMD Radeon RX 6700'; vram = 11 * $gb - 1; ram = 32 * $gb; cpus = 12; height = 1440 }
    @{ name = 'first run, 12282 MiB (a 12 GB card as it reports)'; gpus = '1002|AMD Radeon RX 6700 XT'; vram = 12282 * 1MB; ram = 32 * $gb; cpus = 12; height = 1440 }
    @{ name = 'first run, just under 15 GiB'; gpus = '1002|AMD Radeon RX 6800'; vram = 15 * $gb - 1; ram = 32 * $gb; cpus = 16; height = 1440 }
    @{ name = 'first run, Ryzen graphics, 2 GiB reserve'; gpus = '1002|AMD Radeon(TM) Graphics'; vram = 2 * $gb; ram = 16 * $gb; cpus = 16; height = 1080 }
    @{ name = 'first run, Radeon 8060S, 8 GiB reserve'; gpus = '1002|AMD Radeon(TM) 8060S Graphics'; vram = 8 * $gb; ram = 32 * $gb; cpus = 16; height = 1600 }
    @{ name = 'first run, Radeon 780M, size unknown'; gpus = '1002|AMD Radeon 780M'; vram = 0; ram = 16 * $gb; cpus = 16; height = 1080 }
    @{ name = 'first run, unnamed AMD adapter, 1 GiB'; gpus = '1002|AMD Display Adapter'; vram = 1 * $gb; ram = 16 * $gb; cpus = 8; height = 1080 }
    @{ name = 'first run, Ryzen graphics beside an RX 7600'; gpus = '1002|AMD Radeon(TM) Graphics;1002|AMD Radeon RX 7600'; vram = 8 * $gb; ram = 32 * $gb; cpus = 16; height = 1440 }
    @{ name = 'first run, RX 480 as its driver names it'; gpus = '1002|Radeon (TM) RX 480 Graphics'; vram = 8 * $gb; ram = 16 * $gb; cpus = 8; height = 1080 }
    @{ name = 'first run, 4 GiB, VRAM saving off'; gpus = '1002|AMD Radeon RX 6500 XT'; vram = 4 * $gb; ram = 16 * $gb; cpus = 8; height = 1080
        env = @{ VICTORY_VRAM_SAVING = '0' } }
    # V3.0: the launcher's ray tracing On no longer writes VICTORY_F10_START (the engine does not read it): never set, a caller's left as it is.
    @{ name = 'launcher RT on, first run, 6 GiB (stays off)'; gpus = '1002|AMD Radeon RX 6600M'; vram = 6 * $gb; ram = 16 * $gb; cpus = 12; height = 1080
        env = @{ VICTORY_LAUNCHER_SWITCHES = 'GPU_VENDOR=AMD;RT=hardware' }; expect = @{ VICTORY_F10_START = '(unset)'; BOGDY_RT = 'hardware' } }
    @{ name = 'launcher RT on, first run, Ryzen graphics (stays off)'; gpus = '1002|AMD Radeon(TM) Graphics'; vram = 2 * $gb; ram = 16 * $gb; cpus = 16; height = 1080
        env = @{ VICTORY_LAUNCHER_SWITCHES = 'GPU_VENDOR=AMD;RT=hardware' }; expect = @{ VICTORY_F10_START = '(unset)' } }
    @{ name = 'launcher RT on, F10 off, 8 GiB (caller''s F10 start kept, no raise)'; gpus = '1002|AMD Radeon RX 7600'; vram = 8 * $gb; ram = 16 * $gb; cpus = 16; height = 1080
        ini = "ray_tracing = off`n"; env = @{ VICTORY_LAUNCHER_SWITCHES = 'RT=hardware'; VICTORY_F10_START = 'upscaler=fsr' }
        expect = @{ VICTORY_F10_START = 'upscaler=fsr' } }
    @{ name = 'launcher RT on, F10 off, 4 GiB (stays off)'; gpus = '1002|AMD Radeon RX 6500 XT'; vram = 4 * $gb; ram = 16 * $gb; cpus = 8; height = 1080
        ini = "ray_tracing = off`n"; env = @{ VICTORY_LAUNCHER_SWITCHES = 'RT=hardware' }; expect = @{ VICTORY_F10_START = '(unset)' } }
    @{ name = 'launcher RT on, F10 off, 10 GiB (no raise)'; gpus = '1002|AMD Radeon RX 6700'; vram = 10 * $gb; ram = 32 * $gb; cpus = 12; height = 1440
        ini = "ray_tracing = off`n"; env = @{ VICTORY_LAUNCHER_SWITCHES = 'RT=hardware' }; expect = @{ VICTORY_F10_START = '(unset)' } }
    @{ name = 'launcher RT on, F10 off, 16 GiB (no raise)'; gpus = $xt; vram = 16 * $gb; ram = 32 * $gb; cpus = 12; height = 1440
        ini = "ray_tracing = off`n"; env = @{ VICTORY_LAUNCHER_SWITCHES = 'RT=hardware' }; expect = @{ VICTORY_F10_START = '(unset)' } }
    @{ name = 'launcher RT on, F10 off, GeForce 6 GiB (no raise)'; gpus = '10de|NVIDIA GeForce RTX 4050 Laptop GPU'; vram = 6 * $gb; ram = 16 * $gb; cpus = 12; height = 1080
        ini = "ray_tracing = off`n"; env = @{ VICTORY_LAUNCHER_SWITCHES = 'GPU_VENDOR=NVIDIA;RT=hardware' }; expect = @{ VICTORY_F10_START = '(unset)' } }
    # V2.7: the pacing tuning is set on every start, as in V2.6.0 (inert without AMD's swap chain), whatever the proxy says.
    # V2.7 (user-tested 18-12-2026 run M): an RX 9000 gets AMD's swap chain with the hudless copy; an older Radeon the
    # scripts' 0 and no hudless copy, as in V2.6.0; a value the caller set wins.
    @{ name = 'FG proxy not said, RX 9000: AMD''s swap chain, hudless (V2.7 run M)'; gpus = $xt; vram = 16 * $gb; ram = 32 * $gb; cpus = 12; height = 1440
        expect = @{ BOGDY_FSR_FG_PROXY = 'auto'; BOGDY_FSR_HUDLESS = '1'; BOGDY_FSR_FG_PROXY_HUDLESS = '1'; BOGDY_FSR_FG_PACING_TUNING = '1'; BOGDY_RETIRE_HOLD = '1'; BOGDY_EMPTY_HEAP_RELEASE_S = '10' } }
    @{ name = 'FG proxy not said, RX 7600 (the scripts'' 0, as V2.6.0)'; gpus = '1002|AMD Radeon RX 7600'; vram = 8 * $gb; ram = 16 * $gb; cpus = 16; height = 1080
        expect = @{ BOGDY_FSR_FG_PROXY = '0'; BOGDY_FSR_HUDLESS = '(unset)'; BOGDY_FSR_FG_PROXY_HUDLESS = '(unset)'; BOGDY_FSR_FG_PACING_TUNING = '1'; BOGDY_ASYNC_SAVES = '1' } }
    @{ name = 'FG proxy 0 set by the caller on an RX 9000 wins'; gpus = $xt; vram = 16 * $gb; ram = 32 * $gb; cpus = 12; height = 1440
        env = @{ BOGDY_FSR_FG_PROXY = '0' }; expect = @{ BOGDY_FSR_FG_PROXY = '0'; BOGDY_FSR_FG_PACING_TUNING = '1' } }
    @{ name = 'FG proxy 1: pacing tuning'; gpus = $xt; vram = 16 * $gb; ram = 32 * $gb; cpus = 12; height = 1440
        env = @{ BOGDY_FSR_FG_PROXY = '1' }; expect = @{ BOGDY_FSR_FG_PROXY = '1'; BOGDY_FSR_FG_PACING_TUNING = '1' } }
    @{ name = 'FG proxy on: pacing tuning'; gpus = $xt; vram = 16 * $gb; ram = 32 * $gb; cpus = 12; height = 1440
        env = @{ BOGDY_FSR_FG_PROXY = ' on ' }; expect = @{ BOGDY_FSR_FG_PACING_TUNING = '1' } }
    @{ name = 'FG proxy auto (the engine''s own pick): pacing tuning'; gpus = $xt; vram = 16 * $gb; ram = 32 * $gb; cpus = 12; height = 1440
        env = @{ BOGDY_FSR_FG_PROXY = 'auto' }; expect = @{ BOGDY_FSR_FG_PROXY = 'auto'; BOGDY_FSR_FG_PACING_TUNING = '1' } }
    @{ name = 'FG proxy OFF in capitals (not read as off by the engine): pacing tuning'; gpus = $xt; vram = 16 * $gb; ram = 32 * $gb; cpus = 12; height = 1440
        env = @{ BOGDY_FSR_FG_PROXY = 'OFF' }; expect = @{ BOGDY_FSR_FG_PACING_TUNING = '1' } }
    @{ name = 'FG proxy 0: pacing tuning as V2.6.0'; gpus = $xt; vram = 16 * $gb; ram = 32 * $gb; cpus = 12; height = 1440
        env = @{ BOGDY_FSR_FG_PROXY = '0' }; expect = @{ BOGDY_FSR_FG_PACING_TUNING = '1' } }
    @{ name = 'FG proxy off: pacing tuning as V2.6.0'; gpus = $xt; vram = 16 * $gb; ram = 32 * $gb; cpus = 12; height = 1440
        env = @{ BOGDY_FSR_FG_PROXY = 'off' }; expect = @{ BOGDY_FSR_FG_PACING_TUNING = '1' } }
    @{ name = 'pacing tuning set by the caller, proxy 0'; gpus = $xt; vram = 16 * $gb; ram = 32 * $gb; cpus = 12; height = 1440
        env = @{ BOGDY_FSR_FG_PACING_TUNING = '1' }; expect = @{ BOGDY_FSR_FG_PACING_TUNING = '1' } }
    @{ name = 'saved settings, 12 GB'; gpus = '1002|AMD Radeon RX 6700 XT'; vram = 12 * $gb; ram = 16 * $gb; cpus = 16; height = 1440; ini = $saved }
    @{ name = 'GeForce beside a Ryzen'; gpus = '1002|AMD Radeon(TM) Graphics;10de|NVIDIA GeForce RTX 4070'; vram = 12 * $gb; ram = 32 * $gb; cpus = 16; height = 2160 }
    @{ name = 'other card'; gpus = '8086|Intel(R) Arc(TM) A770'; vram = 16 * $gb; ram = 16 * $gb; cpus = 12; height = 1440 }
    @{ name = 'Intel iGPU, launcher sends AMD'; gpus = '8086|Intel(R) UHD Graphics 770'; vram = 1 * $gb; ram = 16 * $gb; cpus = 12; height = 1080; env = @{ VICTORY_LAUNCHER_SWITCHES = 'GPU_VENDOR=AMD;RT=off' } }
    @{ name = 'Ryzen iGPU + Arc, launcher sends AMD'; gpus = '1002|AMD Radeon(TM) Graphics;8086|Intel(R) Arc(TM) B580 Graphics'; vram = 12 * $gb; ram = 32 * $gb; cpus = 16; height = 1440; env = @{ VICTORY_LAUNCHER_SWITCHES = 'GPU_VENDOR=AMD;RT=off' }
        expect = @{ BOGDY_GPU_VENDOR = 'AMD'; BOGDY_HOST_MAX_WAVE = '32' } }
    # V2.8 hybrid laptops: the engine runs on the AMD adapter (vendor.rs amd_verdict), so the AMD values apply and the other
    # card's request and opt-in are dropped (V2.8: GPU_VENDOR=NVIDIA is no longer taken at all, so nothing is set).
    @{ name = 'hybrid: Ryzen iGPU + RTX 4070, other card asked, safe VRAM opt-in'; gpus = '1002|AMD Radeon(TM) Graphics;10de|NVIDIA GeForce RTX 4070'; vram = 12 * $gb; ram = 32 * $gb; cpus = 16; height = 1440
        env = @{ VICTORY_LAUNCHER_SWITCHES = 'GPU_VENDOR=NVIDIA;RT=off'; VICTORY_NV_SAFE_VRAM = '1' }
        expect = @{ BOGDY_GPU_VENDOR = '(unset)'; BOGDY_HOST_MAX_WAVE = '32'; BOGDY_VRAM_GUARD = '(unset)'; BOGDY_VRAM_TARGET_PCT = '88' } }
    @{ name = 'hybrid: Radeon 780M + Arc A770, no request'; gpus = '1002|AMD Radeon 780M;8086|Intel(R) Arc(TM) A770 Graphics'; vram = 8 * $gb; ram = 16 * $gb; cpus = 16; height = 1080
        expect = @{ BOGDY_GPU_VENDOR = '(unset)'; BOGDY_HOST_MAX_WAVE = '32'; BOGDY_FEED_QUEUES = '1' } }
    @{ name = 'hybrid: Ryzen iGPU + Arc, Intel asked by hand'; gpus = '1002|AMD Radeon(TM) Graphics;8086|Intel(R) Arc(TM) B580 Graphics'; vram = 12 * $gb; ram = 32 * $gb; cpus = 16; height = 1440
        env = @{ BOGDY_GPU_VENDOR = 'INTEL' }; expect = @{ BOGDY_GPU_VENDOR = 'AMD'; BOGDY_HOST_MAX_WAVE = '32' } }
    @{ name = 'Basic Render only, launcher sends AMD'; gpus = 'ROOT|Microsoft Basic Render Driver'; vram = 0; ram = 8 * $gb; cpus = 4; height = 1080; env = @{ VICTORY_LAUNCHER_SWITCHES = 'GPU_VENDOR=AMD;RT=off' } }
    @{ name = 'no adapter listed, launcher sends AMD'; gpus = ''; vram = 0; ram = 8 * $gb; cpus = 4; height = 0; env = @{ VICTORY_LAUNCHER_SWITCHES = 'GPU_VENDOR=AMD;RT=off' } }
    @{ name = 'no adapter listed, launcher sends NVIDIA'; gpus = ''; vram = 0; ram = 8 * $gb; cpus = 4; height = 0; env = @{ VICTORY_LAUNCHER_SWITCHES = 'GPU_VENDOR=NVIDIA;RT=off' } }
    @{ name = 'Basic Render only, launcher sends NVIDIA'; gpus = 'ROOT|Microsoft Basic Render Driver'; vram = 0; ram = 8 * $gb; cpus = 4; height = 1080; env = @{ VICTORY_LAUNCHER_SWITCHES = 'GPU_VENDOR=NVIDIA;RT=off' } }
    @{ name = 'every launcher key'; gpus = $xt; vram = 16 * $gb; ram = 64 * $gb; cpus = 16; height = 1440; dlss = $true
        env = @{ VICTORY_LAUNCHER_SWITCHES = $allKeys; VICTORY_TEXTURE_ROOM_PERCENT = '97'; VICTORY_TEXTURE_PROFILE = 'max-distance'
            BOGDY_HOST_MAX_WAVE = '64'; BOGDY_NOT_A_SWITCH = '1'; BOGDY_LOG = 'info'; BOGDY_CACHE_DIR = 'C:/elsewhere' } }
    @{ name = 'picked size, switches off'; gpus = $xt; vram = 8 * $gb; ram = 32 * $gb; cpus = 12; height = 1440; ini = $picked
        env = @{ VICTORY_PICTURE_MODE = '1080p-to-1440p'; VICTORY_VRAM_SAVING = '0'; VICTORY_PREFETCH = '0'; VICTORY_STREAM_BUDGET_MB = '0'
            VICTORY_KEEP_SETTINGS = '1'; VICTORY_CARD_BUDGET_MB = '7000'; VICTORY_TEXTURE_ROOM_PERCENT = '80' } }
    @{ name = 'ray tracing off, RDNA 2'; gpus = '1002|AMD Radeon RX 6600'; vram = 8 * $gb; ram = 16 * $gb; cpus = 12; height = 1080
        env = @{ BOGDY_RT = 'off'; VICTORY_PICTURE_MODE = 'series-s'; VICTORY_TEXTURE_PROFILE = 'detail' } }
    @{ name = 'ray tracing truly off'; gpus = '1002|AMD Radeon RX 6600'; vram = 8 * $gb; ram = 16 * $gb; cpus = 12; height = 1080
        env = @{ BOGDY_RT = 'off'; VICTORY_RT_TRUE_OFF = '1'; BOGDY_RESOLUTION = '1280x720'; BOGDY_ULTRAWIDE = 'off' } }
    # #342, #452: settings.ini wins over BOGDY_RT since V3.0, so its host_ray_tracing = off has to be forced away: the full
    # off hangs at the first world frame. The caller's BOGDY_RT=hardware does not help; true off and older Radeons keep it.
    @{ name = 'host ray tracing off in the file, RDNA 3'; gpus = '1002|AMD Radeon RX 7700 XT'; vram = 12 * $gb; ram = 32 * $gb; cpus = 12; height = 1080
        ini = "ray_tracing = full`r`nhost_ray_tracing = off`r`n"
        expect = @{ VICTORY_FORCE_HOST_RAY_TRACING = 'hardware'; VICTORY_FORCE_RAY_TRACING = 'off'; BOGDY_RT = 'hardware'; BOGDY_RT_PRESET = 'off' } }
    @{ name = 'host ray tracing off in the file, BOGDY_RT=hardware given'; gpus = $xt; vram = 16 * $gb; ram = 32 * $gb; cpus = 12; height = 1440
        ini = "ray_tracing = lite`nhost_ray_tracing = Off`n"; env = @{ BOGDY_RT = 'hardware' }
        expect = @{ VICTORY_FORCE_HOST_RAY_TRACING = 'hardware'; VICTORY_FORCE_RAY_TRACING = '(unset)'; BOGDY_RT = 'hardware' } }
    @{ name = 'host ray tracing off in the file, true off asked'; gpus = $xt; vram = 16 * $gb; ram = 32 * $gb; cpus = 12; height = 1440
        ini = "host_ray_tracing = off`n"; env = @{ VICTORY_RT_TRUE_OFF = '1' }
        expect = @{ VICTORY_FORCE_HOST_RAY_TRACING = '(unset)'; VICTORY_FORCE_RAY_TRACING = '(unset)' } }
    @{ name = 'host ray tracing off in the file, RDNA 1'; gpus = '1002|AMD Radeon RX 5600 XT'; vram = 6 * $gb; ram = 16 * $gb; cpus = 8; height = 1080
        ini = "host_ray_tracing = off`n"; expect = @{ VICTORY_FORCE_HOST_RAY_TRACING = '(unset)' } }
    @{ name = 'host ray tracing hardware in the file: nothing forced'; gpus = $xt; vram = 16 * $gb; ram = 32 * $gb; cpus = 12; height = 1440
        ini = "ray_tracing = full`nhost_ray_tracing = hardware`n"
        expect = @{ VICTORY_FORCE_HOST_RAY_TRACING = '(unset)'; VICTORY_FORCE_RAY_TRACING = '(unset)' } }
    @{ name = 'launcher ray tracing on over F10 off'; gpus = $xt; vram = 16 * $gb; ram = 16 * $gb; cpus = 12; height = 1440
        ini = "ray_tracing = Off`r`nresolution = 1920x1080`r`n"
        env = @{ VICTORY_LAUNCHER_SWITCHES = 'RT=hardware;RESOLUTION=1280x720'; VICTORY_F10_START = 'upscaler=fsr' } }
    @{ name = 'launcher ray tracing, F10 key given'; gpus = $xt; vram = 16 * $gb; ram = 16 * $gb; cpus = 12; height = 1440
        ini = "ray_tracing = off`n"
        env = @{ VICTORY_LAUNCHER_SWITCHES = 'RT=hardware;RESOLUTION=bad'; VICTORY_F10_START = '!ray_tracing=low;x=1' } }
    @{ name = 'launcher RT off, resolution kept'; gpus = $xt; vram = 16 * $gb; ram = 16 * $gb; cpus = 12; height = 1440
        ini = "ray_tracing = off`n"
        env = @{ VICTORY_LAUNCHER_SWITCHES = 'RT=hardware;RT=off;RESOLUTION=3440x1440'; BOGDY_RESOLUTION = '1600x900' } }
    # Audit A #2: launcher 2.0.0 (no VICTORY_LAUNCHER_VERSION, no settings.ini writes): its choices are forced for the start;
    # the game menu options win over the Play page's scale; launcher 2.2.0 (the marker) forces nothing.
    @{ name = 'launcher 2.0.0: RT off, PS5 on, scale, FG over a file with full RT'; gpus = $xt; vram = 16 * $gb; ram = 32 * $gb; cpus = 12; height = 1440
        ini = "ray_tracing = full`nbogdy_preset = off`n"
        env = @{ VICTORY_LAUNCHER_SWITCHES = 'GPU_VENDOR=AMD;RT=off;UPSCALER_SCALE=0.667;FRAME_GENERATION=2x;HDR=0'; BOGDY_PRESET_PS5 = '1'
            VICTORY_F10_START = 'upscaler_mode=balanced;!texture_detail=high'; VICTORY_PICTURE_MODE = 'series-x' }
        expect = @{ VICTORY_FORCE_RAY_TRACING = 'off'; VICTORY_FORCE_UPSCALER_MODE = 'balanced'; VICTORY_FORCE_FRAME_GENERATION = '2x'
            VICTORY_FORCE_HDR = 'off'; VICTORY_FORCE_TEXTURE_DETAIL = 'high'; VICTORY_FORCE_PICTURE_MODE = 'series-x'; ('VICTORY_FORCE_' + 'BOGDY' + '_PRESET') = 'ps5' } }
    @{ name = 'launcher 2.0.0: PS5 off, RT on raises a file''s off, scale alone'; gpus = $xt; vram = 16 * $gb; ram = 32 * $gb; cpus = 12; height = 1440
        ini = "ray_tracing = off`nbogdy_preset = ps5`n"
        env = @{ VICTORY_LAUNCHER_SWITCHES = 'RT=hardware;UPSCALER_SCALE=0.5;PRESET_PS5=0'; VICTORY_FORCE_HDR = 'on' }
        expect = @{ VICTORY_FORCE_RAY_TRACING = 'full'; VICTORY_FORCE_UPSCALER_MODE = 'performance'; ('VICTORY_FORCE_' + 'BOGDY' + '_PRESET') = 'off'; VICTORY_FORCE_HDR = 'on' } }
    @{ name = 'launcher 2.2.0 (marker): nothing forced'; gpus = $xt; vram = 16 * $gb; ram = 32 * $gb; cpus = 12; height = 1440
        ini = "ray_tracing = full`n"
        env = @{ VICTORY_LAUNCHER_SWITCHES = 'GPU_VENDOR=AMD;RT=off;UPSCALER_SCALE=0.667'; VICTORY_LAUNCHER_VERSION = '2.2.0'; BOGDY_PRESET_PS5 = '1' }
        expect = @{ VICTORY_FORCE_RAY_TRACING = '(unset)'; VICTORY_FORCE_UPSCALER_MODE = '(unset)'; ('VICTORY_FORCE_' + 'BOGDY' + '_PRESET') = '(unset)' } }
    @{ name = 'GeForce by choice'; gpus = "$xt;10de|NVIDIA GeForce RTX 3060"; vram = 12 * $gb; ram = 16 * $gb; cpus = 8; height = 1440
        env = @{ BOGDY_GPU_VENDOR = 'nvidia'; VICTORY_LAUNCHER_SWITCHES = 'REVERB_BYPASS=1' } }
    # V2.5 test4: pipeline family + drawn hold are AMD defaults only on a card of 8.5 GiB or less; a value the caller set wins; FAMILY=0 turns the pair off.
    # `expect` is checked on the Windows side's environment ('(unset)': must not be there).
    @{ name = 'pipelines default, AMD 16 GiB (test4: not set, every pipeline at the start)'; gpus = $xt; vram = 16 * $gb; ram = 32 * $gb; cpus = 12; height = 1440
        expect = @{ BOGDY_PIPELINE_FAMILY = '(unset)'; BOGDY_PIPELINE_HOLD = '(unset)' } }
    @{ name = 'pipelines, user forces both, AMD 16 GiB'; gpus = $xt; vram = 16 * $gb; ram = 32 * $gb; cpus = 12; height = 1440
        env = @{ BOGDY_PIPELINE_FAMILY = '1'; BOGDY_PIPELINE_HOLD = 'drawn' }; expect = @{ BOGDY_PIPELINE_FAMILY = '1'; BOGDY_PIPELINE_HOLD = 'drawn' } }
    @{ name = 'pipelines, user forces HOLD only, AMD 16 GiB'; gpus = $xt; vram = 16 * $gb; ram = 32 * $gb; cpus = 12; height = 1440
        env = @{ BOGDY_PIPELINE_HOLD = 'drawn' }; expect = @{ BOGDY_PIPELINE_FAMILY = '(unset)'; BOGDY_PIPELINE_HOLD = 'drawn' } }
    @{ name = 'pipelines, exactly 8.5 GiB'; gpus = '1002|AMD Radeon RX 6650 XT'; vram = [long](8.5 * $gb); ram = 32 * $gb; cpus = 16; height = 1080
        expect = @{ BOGDY_PIPELINE_FAMILY = '1'; BOGDY_PIPELINE_HOLD = 'drawn' } }
    @{ name = 'pipelines, just above 8.5 GiB'; gpus = '1002|AMD Radeon RX 6650 XT'; vram = [long](8.5 * $gb) + 1; ram = 32 * $gb; cpus = 16; height = 1080
        expect = @{ BOGDY_PIPELINE_FAMILY = '(unset)'; BOGDY_PIPELINE_HOLD = '(unset)' } }
    @{ name = 'pipelines default, AMD 8 GiB'; gpus = '1002|AMD Radeon RX 7600'; vram = 8 * $gb; ram = 16 * $gb; cpus = 16; height = 1080
        expect = @{ BOGDY_PIPELINE_FAMILY = '1'; BOGDY_PIPELINE_HOLD = 'drawn' } }
    @{ name = 'pipelines, user FAMILY=0, AMD 16 GiB'; gpus = $xt; vram = 16 * $gb; ram = 32 * $gb; cpus = 12; height = 1440
        env = @{ BOGDY_PIPELINE_FAMILY = '0' }; expect = @{ BOGDY_PIPELINE_FAMILY = '0'; BOGDY_PIPELINE_HOLD = '(unset)' } }
    @{ name = 'pipelines, user FAMILY=0, AMD 8 GiB'; gpus = '1002|AMD Radeon RX 7600'; vram = 8 * $gb; ram = 16 * $gb; cpus = 16; height = 1080
        env = @{ BOGDY_PIPELINE_FAMILY = '0' }; expect = @{ BOGDY_PIPELINE_FAMILY = '0'; BOGDY_PIPELINE_HOLD = '(unset)' } }
    @{ name = 'pipelines, user HOLD=all'; gpus = $xt; vram = 16 * $gb; ram = 32 * $gb; cpus = 12; height = 1440
        env = @{ BOGDY_PIPELINE_HOLD = 'all' }; expect = @{ BOGDY_PIPELINE_FAMILY = '(unset)'; BOGDY_PIPELINE_HOLD = 'all' } }
    @{ name = 'pipelines, user HOLD=all, AMD 8 GiB'; gpus = '1002|AMD Radeon RX 7600'; vram = 8 * $gb; ram = 16 * $gb; cpus = 16; height = 1080
        env = @{ BOGDY_PIPELINE_HOLD = 'all' }; expect = @{ BOGDY_PIPELINE_FAMILY = '1'; BOGDY_PIPELINE_HOLD = 'all' } }
    @{ name = 'pipelines, GeForce is untouched'; gpus = '10de|NVIDIA GeForce RTX 4070'; vram = 12 * $gb; ram = 32 * $gb; cpus = 16; height = 1440
        expect = @{ BOGDY_PIPELINE_FAMILY = '(unset)'; BOGDY_PIPELINE_HOLD = '(unset)' } }
    # V2.6 opt-in (PR #55): VICTORY_QUAD_LEAN=1 keeps quad variants only on a card of 20 GiB or more (or unknown).
    @{ name = 'quad default, 16 GiB and 32 GB RAM (as V2.5)'; gpus = $xt; vram = 16 * $gb; ram = 32 * $gb; cpus = 12; height = 1440
        expect = @{ BOGDY_KEEP_QUAD = 'all' } }
    @{ name = 'quad lean, 16 GiB and 32 GB RAM'; gpus = $xt; vram = 16 * $gb; ram = 32 * $gb; cpus = 12; height = 1440
        env = @{ VICTORY_QUAD_LEAN = '1' }; expect = @{ BOGDY_KEEP_QUAD = '(unset)'; BOGDY_KEEP_DRAWN_PIPELINES = '1' } }
    @{ name = 'quad lean, 24 GiB and 64 GB RAM'; gpus = '1002|AMD Radeon RX 7900 XTX'; vram = 24 * $gb; ram = 64 * $gb; cpus = 16; height = 2160
        env = @{ VICTORY_QUAD_LEAN = 'on' }; expect = @{ BOGDY_KEEP_QUAD = 'all' } }
    @{ name = 'quad lean, VRAM saving off (unknown card memory)'; gpus = $xt; vram = 16 * $gb; ram = 32 * $gb; cpus = 12; height = 1440
        env = @{ VICTORY_QUAD_LEAN = '1'; VICTORY_VRAM_SAVING = '0' }; expect = @{ BOGDY_KEEP_QUAD = 'all' } }
    # V2.7 opt-in: VICTORY_LOAD_ALL_COMPUTE=1 sets BOGDY_AMD_LOAD_ALL_COMPUTE=1 with 24 GB of RAM or more; off by default.
    @{ name = 'load all compute, default (off)'; gpus = $xt; vram = 16 * $gb; ram = 32 * $gb; cpus = 12; height = 1440
        expect = @{ BOGDY_AMD_LOAD_ALL_COMPUTE = '(unset)' } }
    @{ name = 'load all compute, 32 GB RAM'; gpus = $xt; vram = 16 * $gb; ram = 32 * $gb; cpus = 12; height = 1440
        env = @{ VICTORY_LOAD_ALL_COMPUTE = '1' }; expect = @{ BOGDY_AMD_LOAD_ALL_COMPUTE = '1' } }
    @{ name = 'load all compute, exactly 24 GB RAM, 8 GiB card'; gpus = '1002|AMD Radeon RX 7600'; vram = 8 * $gb; ram = 24 * $gb; cpus = 12; height = 1080
        env = @{ VICTORY_LOAD_ALL_COMPUTE = 'On' }; expect = @{ BOGDY_AMD_LOAD_ALL_COMPUTE = '1'; BOGDY_PIPELINE_HOLD = 'drawn' } }
    @{ name = 'load all compute, 16 GB RAM (not set)'; gpus = $xt; vram = 16 * $gb; ram = 16 * $gb; cpus = 12; height = 1440
        env = @{ VICTORY_LOAD_ALL_COMPUTE = '1' }; expect = @{ BOGDY_AMD_LOAD_ALL_COMPUTE = '(unset)' } }
    @{ name = 'load all compute, the caller''s 0 wins'; gpus = $xt; vram = 16 * $gb; ram = 32 * $gb; cpus = 12; height = 1440
        env = @{ VICTORY_LOAD_ALL_COMPUTE = '1'; BOGDY_AMD_LOAD_ALL_COMPUTE = '0' }; expect = @{ BOGDY_AMD_LOAD_ALL_COMPUTE = '0' } }
    @{ name = 'load all compute, not an AMD card: untouched'; gpus = '10de|NVIDIA GeForce RTX 4070'; vram = 12 * $gb; ram = 32 * $gb; cpus = 16; height = 1440
        env = @{ VICTORY_LOAD_ALL_COMPUTE = '1' }; expect = @{ BOGDY_AMD_LOAD_ALL_COMPUTE = '(unset)' } }
    # Issue #87: an explicit skip_intro = off (or, with nothing in the file, VICTORY_SKIP_INTRO=0) drops -skipToIIS; 'default' keeps it.
    @{ name = 'intro, skip_intro = off'; gpus = $xt; vram = 16 * $gb; ram = 16 * $gb; cpus = 12; height = 1440; ini = "skip_intro = Off`r`n"; skip = $false }
    @{ name = 'intro, skip_intro = default'; gpus = $xt; vram = 16 * $gb; ram = 16 * $gb; cpus = 12; height = 1440; ini = "skip_intro = default`n"; skip = $true }
    @{ name = 'intro, VICTORY_SKIP_INTRO=0'; gpus = $xt; vram = 16 * $gb; ram = 16 * $gb; cpus = 12; height = 1440; env = @{ VICTORY_SKIP_INTRO = '0' }; skip = $false }
    @{ name = 'intro, the file off over VICTORY_SKIP_INTRO=1 (the engine''s order since V3.0)'; gpus = $xt; vram = 16 * $gb; ram = 16 * $gb; cpus = 12; height = 1440
        ini = "skip_intro = off`n"; env = @{ VICTORY_SKIP_INTRO = '1' }; skip = $false }
    @{ name = 'intro, VICTORY_SKIP_INTRO=0, the file on'; gpus = $xt; vram = 16 * $gb; ram = 16 * $gb; cpus = 12; height = 1440
        ini = "skip_intro = on`n"; env = @{ VICTORY_SKIP_INTRO = '0' }; skip = $true }
    @{ name = 'intro, forced off over the file and the variable'; gpus = $xt; vram = 16 * $gb; ram = 16 * $gb; cpus = 12; height = 1440
        ini = "skip_intro = on`n"; env = @{ VICTORY_SKIP_INTRO = '1'; VICTORY_FORCE_SKIP_INTRO = 'Off' }; skip = $false }
    @{ name = 'intro, forced on over the file off'; gpus = $xt; vram = 16 * $gb; ram = 16 * $gb; cpus = 12; height = 1440
        ini = "skip_intro = off`n"; env = @{ VICTORY_FORCE_SKIP_INTRO = 'on' }; skip = $true }
    # V3.1 Deluxe: paths with any letter reach the engine; other switches stay plain ASCII. `folder`: a name for the folder of it all.
    @{ name = 'accents in the folders, the bindings and the mods path'; gpus = $xt; vram = 16 * $gb; ram = 32 * $gb; cpus = 12; height = 1440; folder = $accents
        ini = "bogdy_preset = off`n"; files = @('settings.ini.bak-first')
        env = @{ BOGDY_MNK_BINDINGS = "C:\Users\$accents\AppData\Local\VIctoryBogdy\bindings.ini"; BOGDY_MODS_DIR = "D:\$accents\mods"; BOGDY_LOG = "$([char]0xE9)" }
        expect = @{ BOGDY_MNK_BINDINGS = "C:\Users\$accents\AppData\Local\VIctoryBogdy\bindings.ini"; BOGDY_MODS_DIR = "D:\$accents\mods"; BOGDY_LOG = '(unset)' } }
    @{ name = 'control characters in the bindings and the mods path'; gpus = $xt; vram = 16 * $gb; ram = 32 * $gb; cpus = 12; height = 1440
        env = @{ BOGDY_MNK_BINDINGS = "C:\a`tb.ini"; BOGDY_MODS_DIR = "C:\mods`n" }; expect = @{ BOGDY_MNK_BINDINGS = '(unset)'; BOGDY_MODS_DIR = '(unset)' } }
    # V3.1 Deluxe: a complete settings.ini that cannot be written or read never stops a start. `hold`: another program has it
    # open meanwhile ('Read': it can be read and not replaced; 'None': not even read).
    @{ name = 'complete file from before the tested settings, RDNA 3'; gpus = '1002|AMD Radeon RX 7800 XT'; vram = 16 * $gb; ram = 32 * $gb; cpus = 16; height = 1440
        ini = $untested; want = @{ anisotropy = '16x'; tex_lod_scale_global = '1.5' }; files = 'settings.ini.bak-v23', 'victory-tested-settings-v23', '!settings.ini.new' }
    @{ name = 'complete file, read-only, no marker: the start goes on'; gpus = '1002|AMD Radeon RX 7800 XT'; vram = 16 * $gb; ram = 32 * $gb; cpus = 16; height = 1440
        ini = $untested; readonly = $true; same = $true; say = 'could not be filled in'; never = "where 'default' was"; expect = @{ BOGDY_RESOLUTION = '2560x1440' }
        files = '!settings.ini.bak-v23', '!settings.ini.new', '!victory-tested-settings-v23' }
    @{ name = 'complete file, held and readable, no marker: the start goes on'; gpus = '1002|AMD Radeon RX 7800 XT'; vram = 16 * $gb; ram = 32 * $gb; cpus = 16; height = 1440
        ini = $untested; hold = 'Read'; same = $true; say = 'could not be filled in'; never = "where 'default' was"; expect = @{ BOGDY_RESOLUTION = '2560x1440' }
        files = '!settings.ini.new', '!victory-tested-settings-v23' }
    @{ name = 'complete file, held and not readable, no marker: the start goes on'; gpus = '1002|AMD Radeon RX 7800 XT'; vram = 16 * $gb; ram = 32 * $gb; cpus = 16; height = 1440
        ini = $untested; hold = 'None'; same = $true; say = 'could not be read'; expect = @{ VICTORY_FORCE_HOST_RAY_TRACING = 'hardware' }
        files = '!settings.ini.bak-v23', '!settings.ini.bak-first', '!settings.ini.new', '!victory-tested-settings-v23' }
    @{ name = 'complete file, held and not readable, RX 9000, test profile, old launcher: the start goes on'; gpus = $xt; vram = 16 * $gb; ram = 32 * $gb; cpus = 12; height = 1440
        ini = $full; hold = 'None'; marker = 'victory-tested-settings-v23'; same = $true; say = 'could not be read'
        env = @{ VICTORY_TEXTURE_PROFILE = 'far-levels'; VICTORY_TEXTURE_ROOM_PERCENT = '70'; VICTORY_LAUNCHER_SWITCHES = 'RT=hardware' }
        files = '!settings.ini.bak-hudless', '!settings.ini.new', '!victory-fsr-hudless-v31' }
    @{ name = 'few rows, held and not readable: the start goes on'; gpus = $xt; vram = 16 * $gb; ram = 32 * $gb; cpus = 12; height = 1440
        ini = "bogdy_preset = off`n"; hold = 'None'; same = $true; say = 'could not be read'; never = 'fill in the rest'
        files = '!settings.ini.bak-first', '!settings.ini.new', '!victory-tested-settings-v23' }
    # `hidden`: settings.ini has the hidden attribute, which Get-Item does not find without -Force.
    @{ name = 'complete file, hidden, with the marker: the start goes on'; gpus = '1002|AMD Radeon RX 7800 XT'; vram = 16 * $gb; ram = 32 * $gb; cpus = 16; height = 1440
        ini = ($full -replace '1920x1080', '3440x1440'); marker = 'victory-tested-settings-v23'; hidden = $true; same = $true; expect = @{ BOGDY_RESOLUTION = '3440x1440' }
        files = '!settings.ini.bak-v23', '!settings.ini.bak-first', '!settings.ini.new' }
    @{ name = 'complete file, hidden and read-only, no marker: the start goes on'; gpus = '1002|AMD Radeon RX 7800 XT'; vram = 16 * $gb; ram = 32 * $gb; cpus = 16; height = 1440
        ini = $untested; hidden = $true; readonly = $true; same = $true; say = 'could not be filled in'; never = "where 'default' was"; expect = @{ BOGDY_RESOLUTION = '2560x1440' }
        files = '!settings.ini.bak-v23', '!settings.ini.new', '!victory-tested-settings-v23' }
    @{ name = 'complete file, hidden, no marker: filled in like any other'; gpus = '1002|AMD Radeon RX 7800 XT'; vram = 16 * $gb; ram = 32 * $gb; cpus = 16; height = 1440
        ini = $untested; hidden = $true; want = @{ anisotropy = '16x'; tex_lod_scale_global = '1.5' }; files = 'settings.ini.bak-v23', 'victory-tested-settings-v23', '!settings.ini.new' }
    # V3.1 Deluxe: a settings.ini with only what the launcher saved before the first start is completed. `want`: rows of the
    # written file; `same`: the file must not change by a byte; `files`: files that must be there after ('!name': must not);
    # `marker`: files there before the start; `readonly`: settings.ini cannot be written; `say`, `never`: patterns the console
    # text of both sides must have and must not have.
    @{ name = 'few rows, settings.ini is read-only: the start goes on'; gpus = $xt; vram = 16 * $gb; ram = 32 * $gb; cpus = 12; height = 1440
        ini = "bogdy_preset = off`n"; readonly = $true; same = $true; say = 'could not be completed'; never = 'fill in the rest'
        files = '!settings.ini.bak-first', '!settings.ini.new', '!victory-tested-settings-v23' }
    @{ name = 'fsr_hudless off, RX 9000, settings.ini is read-only: the start goes on'; gpus = $xt; vram = 16 * $gb; ram = 32 * $gb; cpus = 12; height = 1440
        ini = $full; marker = 'victory-tested-settings-v23'; readonly = $true; same = $true; say = 'could not be brought up to date'
        files = '!settings.ini.bak-hudless', '!settings.ini.new', '!victory-fsr-hudless-v31' }
    @{ name = 'launcher''s first file, only the preset, 16 GB'; gpus = $xt; vram = 16 * $gb; ram = 32 * $gb; cpus = 12; height = 1440
        ini = "`n[picture]`nbogdy_preset = off`n"; expect = @{ BOGDY_RESOLUTION = '2560x1440' }
        want = @{ bogdy_preset = 'off'; resolution = '2560x1440'; frame_rate = 'unlimited'; anisotropy = '16x'; tex_lod_scale_global = '1.5'; ray_tracing = 'full'; fsr_version = '4'; frame_generation = '2x'
            image_preset = 'default'; upscaler_mode = 'ultra quality'; directional_shadow_quality = 'default'; local_shadow_quality = 'default'; reflection_quality = 'medium'; motion_blur = 'default' }
        files = 'settings.ini.bak-first', 'victory-tested-settings-v23', '!settings.ini.bak-v23', '!settings.ini.new'
        say = 'among them resolution = 2560x1440, frame_generation = 2x, ray_tracing = full\. Yours stay: bogdy_preset'; never = 'First install,|saved before' }
    @{ name = 'launcher''s first file, preset and HDR, 12 GB'; gpus = '1002|AMD Radeon RX 6700 XT'; vram = 12 * $gb; ram = 16 * $gb; cpus = 12; height = 1440
        ini = "[picture]`r`nbogdy_preset = ps5`r`nhdr = on ; mine`r`n"; want = @{ bogdy_preset = 'ps5'; hdr = 'on'; ray_tracing = 'full'; tex_lod_scale_global = '1.5' }; files = @('settings.ini.bak-first') }
    @{ name = 'launcher''s first file, 8 GB'; gpus = '1002|AMD Radeon RX 7600'; vram = 8 * $gb; ram = 16 * $gb; cpus = 16; height = 1080
        ini = "[picture]`nbogdy_preset = off`n"; want = @{ ray_tracing = 'lite'; frame_generation = 'off'; tex_lod_scale_global = 'default'; resolution = '1920x1080'; image_preset = 'default'; upscaler_mode = 'quality'; directional_shadow_quality = 'medium'; local_shadow_quality = 'medium' }; files = @('settings.ini.bak-first') }
    @{ name = 'launcher''s first file, 6 GB'; gpus = '1002|AMD Radeon RX 6600M'; vram = 6 * $gb; ram = 16 * $gb; cpus = 12; height = 1080
        ini = "bogdy_preset = off"; want = @{ bogdy_preset = 'off'; ray_tracing = 'off'; frame_generation = 'off'; image_preset = 'default'; upscaler_mode = 'quality'; directional_shadow_quality = 'medium'; local_shadow_quality = 'medium' }; files = @('settings.ini.bak-first') }
    # 3.1.1: the highest set by memory and family, and never on a file that was played with.
    @{ name = 'quality, few rows, 10 GB'; gpus = '1002|AMD Radeon RX 6700'; vram = 10 * $gb; ram = 32 * $gb; cpus = 12; height = 1440
        ini = "bogdy_preset = off`n"; want = @{ image_preset = 'default'; upscaler_mode = 'ultra quality'; tex_lod_scale_global = 'default' } }
    @{ name = 'quality, few rows, older than RDNA 2, 16 GB'; gpus = '1002|AMD Radeon VII'; vram = 16 * $gb; ram = 32 * $gb; cpus = 12; height = 1440
        ini = "bogdy_preset = off`n"; want = @{ image_preset = 'default'; upscaler_mode = 'quality'; directional_shadow_quality = 'medium' } }
    @{ name = 'quality, few rows, card memory unknown'; gpus = '1002|AMD Radeon RX 7800 XT'; vram = 0; ram = 32 * $gb; cpus = 12; height = 1440
        ini = "bogdy_preset = off`n"; want = @{ image_preset = 'default'; upscaler_mode = 'quality'; local_shadow_quality = 'medium' } }
    @{ name = 'quality, few rows, another maker''s card'; gpus = '10de|NVIDIA GeForce RTX 4070'; vram = 12 * $gb; ram = 32 * $gb; cpus = 16; height = 1440
        ini = "bogdy_preset = off`n"; want = @{ image_preset = 'default'; upscaler_mode = 'quality'; directional_shadow_quality = 'default' } }
    @{ name = 'quality, few rows, played with before'; gpus = $xt; vram = 16 * $gb; ram = 32 * $gb; cpus = 12; height = 1440; marker = 'effective.json'
        ini = "bogdy_preset = off`n"; want = @{ image_preset = 'default'; upscaler_mode = 'quality'; directional_shadow_quality = 'default'; reflection_quality = 'default'; resolution = '2560x1440' }
        say = 'was played with before' }
    @{ name = 'launcher''s first file, rows of the player over the tier, default too'; gpus = '1002|AMD Radeon RX 6600M'; vram = 6 * $gb; ram = 16 * $gb; cpus = 12; height = 1440
        ini = "[picture]`nresolution = 3440x1440`nanisotropy = default`nbogdy_preset = off`nray_tracing = lite`nray_tracing = full`n[ray_tracing]`nhost_ray_tracing = hardware`nempty =`n; note = 1`n"
        want = @{ resolution = '3440x1440'; anisotropy = 'default'; ray_tracing = 'full'; host_ray_tracing = 'hardware'; frame_generation = 'off'; upscaler = 'fsr' }
        expect = @{ BOGDY_RESOLUTION = '3440x1440'; VICTORY_RESOLUTION_SOURCE = 'picked' }; files = @('settings.ini.bak-first') }
    @{ name = 'an empty settings.ini'; gpus = $xt; vram = 16 * $gb; ram = 32 * $gb; cpus = 12; height = 1440; ini = ''; want = @{ resolution = '2560x1440' }; files = @('settings.ini.bak-first') }
    @{ name = 'few rows, the settings were written here before'; gpus = $xt; vram = 16 * $gb; ram = 32 * $gb; cpus = 12; height = 1440
        ini = "bogdy_preset = off`n"; marker = 'victory-tested-settings-v23'; same = $true; files = @('!settings.ini.bak-first') }
    @{ name = 'few rows, VICTORY_KEEP_SETTINGS=1'; gpus = $xt; vram = 16 * $gb; ram = 32 * $gb; cpus = 12; height = 1440
        ini = "bogdy_preset = off`nfsr_hudless = off`n"; env = @{ VICTORY_KEEP_SETTINGS = '1' }; same = $true
        files = '!settings.ini.bak-first', '!victory-tested-settings-v23', '!victory-fsr-hudless-v31' }
    @{ name = 'a complete file, RDNA 3: not a byte'; gpus = '1002|AMD Radeon RX 7800 XT'; vram = 16 * $gb; ram = 32 * $gb; cpus = 16; height = 1440
        ini = $full; marker = 'victory-tested-settings-v23'; same = $true; files = '!settings.ini.bak-first', '!settings.ini.bak-hudless', '!victory-fsr-hudless-v31' }
    @{ name = 'a complete file without the resolution row and the marker: not a first install'; gpus = '1002|AMD Radeon RX 7800 XT'; vram = 16 * $gb; ram = 32 * $gb; cpus = 16; height = 1440
        ini = $oldFull; same = $true; files = @('!settings.ini.bak-first') }
    # V3.1 Deluxe: the 'fsr_hudless = off' our own template wrote, once and only on an RX 9000.
    @{ name = 'fsr_hudless off, RX 9000, first time'; gpus = $xt; vram = 16 * $gb; ram = 32 * $gb; cpus = 12; height = 1440
        ini = $full; marker = 'victory-tested-settings-v23'; want = @{ fsr_hudless = 'default'; resolution = '1920x1080'; anisotropy = '8x' }
        files = 'settings.ini.bak-hudless', 'victory-fsr-hudless-v31', '!settings.ini.new'; say = 'if you had chosen'; never = 'not by you' }
    @{ name = 'fsr_hudless off, RX 9000, put there after that'; gpus = $xt; vram = 16 * $gb; ram = 32 * $gb; cpus = 12; height = 1440
        ini = $full; marker = 'victory-tested-settings-v23', 'victory-fsr-hudless-v31'; same = $true; files = @('!settings.ini.bak-hudless') }
    @{ name = 'fsr_hudless on, RX 9000: only the marker'; gpus = $xt; vram = 16 * $gb; ram = 32 * $gb; cpus = 12; height = 1440
        ini = ($full -replace 'fsr_hudless = off', 'fsr_hudless = on'); marker = 'victory-tested-settings-v23'; same = $true; files = '!settings.ini.bak-hudless', 'victory-fsr-hudless-v31' }
    # V3.1 Deluxe: values forced for one start that the engine takes from the scripts' variables only.
    @{ name = 'forced size, ultrawide and picture mode over file, launcher and caller'; gpus = $xt; vram = 16 * $gb; ram = 32 * $gb; cpus = 12; height = 1440; ini = $full
        env = @{ VICTORY_FORCE_RESOLUTION = '1280x720'; VICTORY_FORCE_ULTRAWIDE = 'Off'; VICTORY_FORCE_PICTURE_MODE = 'series-s'; BOGDY_RESOLUTION = '3840x2160'; BOGDY_ULTRAWIDE = 'on'; VICTORY_PICTURE_MODE = 'series-x' }
        expect = @{ BOGDY_RESOLUTION = '1280x720'; BOGDY_ULTRAWIDE = 'off'; VICTORY_RESOLUTION_SOURCE = 'picked' }; console = 'series-s' }
    @{ name = 'forced picture mode gives its size'; gpus = $xt; vram = 16 * $gb; ram = 32 * $gb; cpus = 12; height = 1080; ini = ($full -replace '1920x1080', '2560x1440')
        env = @{ VICTORY_FORCE_PICTURE_MODE = 'native-1440p'; VICTORY_PICTURE_MODE = 'series-s' }; expect = @{ BOGDY_RESOLUTION = '2560x1440' }; console = 'series-x' }
    @{ name = 'host ray tracing off with a comment behind it'; gpus = $xt; vram = 16 * $gb; ram = 32 * $gb; cpus = 12; height = 1440
        ini = "host_ray_tracing = off ; mine`n"; expect = @{ VICTORY_FORCE_HOST_RAY_TRACING = 'hardware' } }
    # V3.1 Deluxe: -Experiment hang-retreat after a hang (Windows only): a saved vram_target no longer beats it, a lower one stays.
    @{ name = 'hang retreat, 95% saved'; gpus = $xt; vram = 16 * $gb; ram = 32 * $gb; cpus = 12; height = 1440; ini = "vram_target = 95%`n"; experiment = 'hang-retreat'
        expectPlay = @{ VICTORY_FORCE_VRAM_TARGET = '75%'; BOGDY_VRAM_TARGET_PCT = '75'; BOGDY_AMD_VRAM_PCT = '75' }; say = 'card memory target 75% for this start' }
    @{ name = 'hang retreat, 60% saved'; gpus = $xt; vram = 16 * $gb; ram = 32 * $gb; cpus = 12; height = 1440; ini = "vram_target = 60%`n"; experiment = 'hang-retreat'
        expectPlay = @{ VICTORY_FORCE_VRAM_TARGET = '(unset)' }; say = 'the 60% saved in settings.ini stays' }
    @{ name = 'hang retreat, nothing saved, texture room 60'; gpus = $xt; vram = 16 * $gb; ram = 32 * $gb; cpus = 12; height = 1440; ini = "vram_target = default`n"; experiment = 'hang-retreat'
        env = @{ VICTORY_TEXTURE_ROOM_PERCENT = '60' }; expectPlay = @{ VICTORY_FORCE_VRAM_TARGET = '60%'; BOGDY_VRAM_TARGET_PCT = '60' }; say = 'card memory target 60% for this start' }
    @{ name = 'hang retreat, the caller forces 88%'; gpus = $xt; vram = 16 * $gb; ram = 32 * $gb; cpus = 12; height = 1440; ini = "vram_target = 95%`n"; experiment = 'hang-retreat'
        env = @{ VICTORY_FORCE_VRAM_TARGET = '88%' }; expectPlay = @{ VICTORY_FORCE_VRAM_TARGET = '88%' }
        say = 'no effect: your VICTORY_FORCE_VRAM_TARGET=88% wins'; never = 'card memory target 75%' }
    # V2.6 safety net after a GPU hang (ENV_AMD.ps1 Use-BogdySlabReuseFallback; play only, AMD only). `slab`: the count file
    # left in both sides' logs folders; `reuse`: the BOGDY_COPY_SLAB_REUSE the play start must get ('(unset)': none; the
    # prepare start keeps the caller's); `left`: the count after the play start ('(none)': no file; prepare leaves it).
    @{ name = 'hang safety net, 3 starts left, the caller asks for the reuse'; gpus = $xt; vram = 16 * $gb; ram = 32 * $gb; cpus = 12; height = 1440
        env = @{ BOGDY_COPY_SLAB_REUSE = '1' }; slab = "3`r`n20261217-x-runtime.log: host GPU device removed`r`n"; reuse = '0'; left = '2' }
    @{ name = 'hang safety net, the last start'; gpus = $xt; vram = 16 * $gb; ram = 32 * $gb; cpus = 12; height = 1440
        slab = "1`n20261217-x-runtime.log: DXGI_ERROR_DEVICE_HUNG`n"; reuse = '0'; left = '(none)' }
    @{ name = 'hang safety net, a count above 3'; gpus = $xt; vram = 16 * $gb; ram = 32 * $gb; cpus = 12; height = 1440
        slab = "9`n"; reuse = '0'; left = '2' }
    @{ name = 'hang safety net, a count not readable, 8 GB'; gpus = '1002|AMD Radeon RX 7600'; vram = 8 * $gb; ram = 16 * $gb; cpus = 16; height = 1080
        slab = "several`n"; reuse = '0'; left = '(none)' }
    @{ name = 'hang safety net, a count spent'; gpus = $xt; vram = 16 * $gb; ram = 32 * $gb; cpus = 12; height = 1440
        slab = "0`n"; reuse = '(unset)'; left = '(none)' }
    @{ name = 'hang safety net off (VICTORY_HANG_FALLBACK=0)'; gpus = $xt; vram = 16 * $gb; ram = 32 * $gb; cpus = 12; height = 1440
        env = @{ BOGDY_COPY_SLAB_REUSE = '1'; VICTORY_HANG_FALLBACK = '0' }; slab = "3`n"; reuse = '1'; left = '3' }
    @{ name = 'hang safety net, a GeForce is untouched'; gpus = '10de|NVIDIA GeForce RTX 4070'; vram = 12 * $gb; ram = 32 * $gb; cpus = 16; height = 1440
        slab = "3`n"; reuse = '(unset)'; left = '3' }
    @{ name = 'hang safety net, an Intel card is untouched'; gpus = '8086|Intel(R) Arc(TM) A770'; vram = 16 * $gb; ram = 16 * $gb; cpus = 12; height = 1440
        env = @{ BOGDY_COPY_SLAB_REUSE = '1' }; slab = "2`n"; reuse = '1'; left = '2' }
)

function Test-ConsoleText($Scenario, [string]$Side, [string]$Text) {
    if (!$Scenario.ContainsKey('readonly') -and !$Scenario.ContainsKey('hold') -and $Text -match '(?m)^.*settings\.ini.*could not be .*$') { $problems.Add("$($Scenario.name) ($Side): $($Matches[0].Trim())") }
    if ([regex]::Matches($Text, 'settings\.ini could not be read').Count -gt 1) { $problems.Add("$($Scenario.name) ($Side): said more than once that settings.ini could not be read") }
    if ($Scenario.ContainsKey('say') -and $Text -notmatch $Scenario.say) { $problems.Add("$($Scenario.name) ($Side): the console text lacks '$($Scenario.say)'") }
    if ($Scenario.ContainsKey('never') -and $Text -match $Scenario.never) { $problems.Add("$($Scenario.name) ($Side): the console text has '$($Scenario.never)'") }
}

function Format-Value([string]$Name, [string]$Value) {
    if ($Name -match '_(DIR|PATH)$') { return $Value.Replace('\', '/') }
    $Value
}

$temp = Join-Path ([IO.Path]::GetTempPath()) "victory-parity-$PID-$([guid]::NewGuid().ToString('N').Substring(0,8))"
$before = @{}
foreach ($item in @(Get-ChildItem env:BOGDY_*, env:VICTORY_*, env:PARITY_*, env:DOTNET_PROCESSOR_COUNT -ErrorAction SilentlyContinue)) { $before[$item.Name] = $item.Value }
$consoleEncoding = [Console]::OutputEncoding
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
function Open-HeldFile($Scenario, [string]$Path) {
    if ($Scenario.ContainsKey('hold')) { [IO.File]::Open($Path, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]$Scenario.hold) }
}
function Clear-CheckEnvironment { foreach ($item in @(Get-ChildItem env:BOGDY_*, env:VICTORY_*, env:PARITY_* -ErrorAction SilentlyContinue)) { Remove-Item "env:$($item.Name)" } }
try {
    $n = 0
    # -Only <regex>: just the simulated PCs whose name matches (while writing one; a full run is the check).
    $all = $scenarios.Count
    if ($Only) { $scenarios = @($scenarios | Where-Object { $_.name -match $Only }) }
    foreach ($s in $scenarios) {
        $n++
        foreach ($mode in 'play', 'prepare') {
            $dir = Join-Path $temp "$n-$mode$(if ($s.ContainsKey('folder')) { " $($s.folder)" })"
            $release = Join-Path $dir 'root'
            New-Item -ItemType Directory -Force (Join-Path $release 'scripts'), (Join-Path $release 'fsr'), (Join-Path $dir 'game'), (Join-Path $dir 'logs'), (Join-Path $dir 'logs-sh') | Out-Null
            if ($s.ContainsKey('dlss')) { New-Item -ItemType Directory -Force (Join-Path $release 'dlss') | Out-Null }
            foreach ($name in 'ENV_AMD.ps1', 'PLAY_AMD.ps1', 'PREPARE_AMD.ps1', 'START_CHECKS_AMD.ps1', 'engine-switches.txt', 'default-settings.ini') {
                Copy-Item -LiteralPath (Join-Path $PSScriptRoot $name) -Destination (Join-Path $release 'scripts')
            }
            New-Item -ItemType File (Join-Path $release 'victory-amd.exe'), (Join-Path $dir 'game\game_scarlett_master.exe') | Out-Null
            foreach ($side in 'win', 'sh') {
                New-Item -ItemType Directory -Force (Join-Path $dir "data-$side") | Out-Null
                if ($s.ContainsKey('ini')) {
                    New-Item -ItemType Directory -Force (Join-Path $dir "data-$side\7952987A") | Out-Null
                    [IO.File]::WriteAllText((Join-Path $dir "data-$side\7952987A\settings.ini"), $s.ini)
                    if ($s.ContainsKey('readonly')) { (Get-Item -LiteralPath (Join-Path $dir "data-$side\7952987A\settings.ini")).IsReadOnly = $true }
                    if ($s.ContainsKey('hidden')) { (Get-Item -LiteralPath (Join-Path $dir "data-$side\7952987A\settings.ini") -Force).Attributes += 'Hidden' }
                    if ($s.ContainsKey('marker')) { foreach ($m in @($s.marker)) { [IO.File]::WriteAllText((Join-Path $dir "data-$side\7952987A\$m"), '') } }
                }
            }
            # The safety net's count after a GPU hang, the same in both sides' logs folders (logs: Windows, logs-sh: Linux).
            if ($s.ContainsKey('slab')) { foreach ($l in 'logs', 'logs-sh') { [IO.File]::WriteAllText((Join-Path $dir "$l\gpu-hang-slab-reuse-off.txt"), $s.slab) } }
            if ($s.ContainsKey('experiment')) { [IO.File]::WriteAllText((Join-Path $dir 'logs\gpu-hang-retreat.txt'), 'x-runtime.log') }
            $vars = if ($s.ContainsKey('env')) { $s.env } else { @{} }
            $fwd = { param($p) $p.Replace('\', '/') }
            $spec = @{ mode = $mode; root = $release; game = (Join-Path $dir 'game'); cache = (Join-Path $dir 'cache'); data = (Join-Path $dir 'data-win')
                logs = (Join-Path $dir 'logs'); gpus = $s.gpus; vram = [long]$s.vram; ram = [long]$s.ram; height = $s.height; env = $vars
                experiment = $(if ($s.ContainsKey('experiment')) { $s.experiment } else { '' }) }
            $specFile = Join-Path $dir 'spec.json'
            $spec | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath $specFile -Encoding utf8

            Clear-CheckEnvironment
            $env:DOTNET_PROCESSOR_COUNT = "$($s.cpus)"
            $held = Open-HeldFile $s (Join-Path $dir 'data-win\7952987A\settings.ini')
            try { $out = & $pwsh -NoProfile -File $PSCommandPath -Child $specFile 2>&1 } finally { if ($held) { $held.Dispose() } }
            $line = @($out | ForEach-Object { "$_" } | Where-Object { $_.StartsWith('@@PARITY@@') }) | Select-Object -Last 1
            if (!$line) { throw "$($s.name) ($mode): the Windows side failed:`n$($out -join "`n")" }
            $win = $line.Substring(10) | ConvertFrom-Json
            # -Experiment is an argument of PLAY_AMD.ps1 only: its text too.
            if ($mode -eq 'play' -or !$s.ContainsKey('experiment')) { Test-ConsoleText $s "$mode, Windows" ($out -join "`n") }

            # What must hold on the Windows side alone; the Linux side is compared with it below.
            if ($mode -eq 'play' -and $s.ContainsKey('expectPlay')) {
                foreach ($k in $s.expectPlay.Keys) {
                    $prop = $win.env.PSObject.Properties[$k]
                    $got = if ($prop) { "$($prop.Value)" } else { '(unset)' }
                    if ($got -cne $s.expectPlay[$k]) { $problems.Add("$($s.name) ($mode): $k expected '$($s.expectPlay[$k])', Windows gave '$got'") }
                }
            }
            if ($mode -eq 'play' -and $s.ContainsKey('console') -and (@($win.args) -join ' ') -notlike "*--console $($s.console)*") { $problems.Add("$($s.name): console expected $($s.console), arguments '$(@($win.args) -join ' ')'") }
            $title = Join-Path $dir 'data-win\7952987A'
            $written = if (Test-Path -LiteralPath (Join-Path $title 'settings.ini')) { [IO.File]::ReadAllText((Join-Path $title 'settings.ini')) } else { '' }
            if ($s.ContainsKey('same') -and $written -cne $s.ini) { $problems.Add("$($s.name) ($mode): settings.ini changed") }
            if ($s.ContainsKey('want')) {
                foreach ($k in $s.want.Keys) {
                    $found = @([regex]::Matches($written, "(?m)^$k = ([^\r\n]*)") | ForEach-Object { $_.Groups[1].Value })
                    if ($found.Count -ne 1 -or $found[0] -cne $s.want[$k]) { $problems.Add("$($s.name) ($mode): settings.ini $k expected '$($s.want[$k])', found '$($found -join "', '")'") }
                }
            }
            if ($s.ContainsKey('files')) {
                foreach ($f in @($s.files)) {
                    if ((Test-Path -LiteralPath (Join-Path $title $f.TrimStart('!'))) -eq $f.StartsWith('!')) { $problems.Add("$($s.name) ($mode): $f") }
                }
                foreach ($bak in 'settings.ini.bak-first', 'settings.ini.bak-hudless') {
                    $b = Join-Path $title $bak
                    if ((Test-Path -LiteralPath $b) -and [IO.File]::ReadAllText($b) -cne $s.ini) { $problems.Add("$($s.name) ($mode): $bak is not the file as it was") }
                }
            }
            # -Experiment is an argument of PLAY_AMD.ps1 only.
            if ($s.ContainsKey('experiment')) { continue }

            Clear-CheckEnvironment
            foreach ($k in $vars.Keys) { Set-Item "env:$k" $vars[$k] }
            $env:PARITY_GPUS = $s.gpus; $env:PARITY_VRAM = "$([long]$s.vram)"; $env:PARITY_RAM = "$([long]$s.ram)"
            $env:PARITY_CPUS = "$($s.cpus)"; $env:PARITY_HEIGHT = "$($s.height)"
            # Git Bash reads a file held with no sharing all the same: parity_dump.sh makes the reading fail itself.
            if ($s.ContainsKey('hold') -and $s.hold -eq 'None') { $env:PARITY_UNREADABLE = '1' }
            $held = Open-HeldFile $s (Join-Path $dir 'data-sh\7952987A\settings.ini')
            try {
                $out = & $bash (& $fwd (Join-Path $linux 'tests\parity_dump.sh')) $mode (& $fwd $release) (& $fwd $spec.cache) `
                    (& $fwd (Join-Path $dir 'data-sh')) (& $fwd $spec.game) (& $fwd (Join-Path $dir 'logs-sh')) 2>&1
            } finally { if ($held) { $held.Dispose() } }
            if ($LASTEXITCODE -ne 0) { throw "$($s.name) ($mode): the Linux side failed:`n$($out -join "`n")" }
            Test-ConsoleText $s "$mode, Linux" ($out -join "`n")
            Clear-CheckEnvironment

            $sh = @{}; $shArgs = @()
            foreach ($l in $out | ForEach-Object { "$_" }) {
                if ($l.StartsWith('@E ')) { $k, $v = $l.Substring(3).Split('=', 2); $sh[$k] = Format-Value $k $v }
                elseif ($l.StartsWith('@A ')) { $shArgs += $l.Substring(3) }
            }
            $expected = @{}
            foreach ($p in $win.env.PSObject.Properties) { $expected[$p.Name] = Format-Value $p.Name ($p.Value.Replace('data-win', 'data-sh')) }
            foreach ($k in @($expected.Keys) + @($sh.Keys) | Sort-Object -Unique) {
                $a = if ($expected.ContainsKey($k)) { $expected[$k] } else { '(unset)' }
                $b = if ($sh.ContainsKey($k)) { $sh[$k] } else { '(unset)' }
                if ($a -cne $b) { $problems.Add("$($s.name) ($mode): $k Windows '$a', Linux '$b'") }
            }
            if ($s.ContainsKey('expect')) {
                foreach ($k in $s.expect.Keys) {
                    $prop = $win.env.PSObject.Properties[$k]
                    $got = if ($prop) { "$($prop.Value)" } else { '(unset)' }
                    if ($got -cne $s.expect[$k]) { $problems.Add("$($s.name) ($mode): $k expected '$($s.expect[$k])', Windows gave '$got'") }
                }
            }
            if ($s.ContainsKey('slab')) {
                $prop = $win.env.PSObject.Properties['BOGDY_COPY_SLAB_REUSE']
                $got = if ($prop) { "$($prop.Value)" } else { '(unset)' }
                $want = if ($mode -eq 'play') { $s.reuse } elseif ($vars.ContainsKey('BOGDY_COPY_SLAB_REUSE')) { $vars['BOGDY_COPY_SLAB_REUSE'] } else { '(unset)' }
                if ($got -cne $want) { $problems.Add("$($s.name) ($mode): BOGDY_COPY_SLAB_REUSE expected '$want', Windows gave '$got'") }
                $wantLeft = if ($mode -eq 'play') { $s.left } else { ($s.slab -split "`r?`n")[0].Trim() }
                foreach ($l in 'logs', 'logs-sh') {
                    $f = Join-Path $dir "$l\gpu-hang-slab-reuse-off.txt"
                    $left = if (Test-Path -LiteralPath $f) { "$(Get-Content -LiteralPath $f -TotalCount 1 | Select-Object -First 1)".Trim() } else { '(none)' }
                    if ($left -cne $wantLeft) { $problems.Add("$($s.name) ($mode): safety net count in $l expected '$wantLeft', found '$left'") }
                }
            }
            # The Linux side gets forward-slash paths; the title's path is compared the same way.
            $a = (@($win.args) | ForEach-Object { "$_".Replace('\', '/') }) -join ' '
            $b = ($shArgs | ForEach-Object { "$_".Replace('\', '/') }) -join ' '
            if ($a -cne $b) { $problems.Add("$($s.name) ($mode): arguments Windows '$a', Linux '$b'") }
            # `skip`: whether the play start passes the title's -skipToIIS (issue #87).
            if ($mode -eq 'play' -and $s.ContainsKey('skip') -and ((@($win.args) -contains '-skipToIIS') -ne $s.skip)) { $problems.Add("$($s.name) (play): -skipToIIS expected $($s.skip), arguments '$a'") }
            foreach ($file in '7952987A\settings.ini', '7952987A\victory-tested-settings-v23', '7952987A\settings.ini.bak-v23', '7952987A\settings.ini.bak-first',
                '7952987A\settings.ini.bak-hudless', '7952987A\victory-fsr-hudless-v31') {
                $w = Join-Path $dir "data-win\$file"; $l = Join-Path $dir "data-sh\$file"
                $wh = if (Test-Path -LiteralPath $w) { (Get-FileHash -LiteralPath $w).Hash } else { '(none)' }
                $lh = if (Test-Path -LiteralPath $l) { (Get-FileHash -LiteralPath $l).Hash } else { '(none)' }
                if ($wh -ne $lh) { $problems.Add("$($s.name) ($mode): $file differs") }
            }
        }
    }
}
finally {
    [Console]::OutputEncoding = $consoleEncoding
    Clear-CheckEnvironment
    Remove-Item env:DOTNET_PROCESSOR_COUNT -ErrorAction SilentlyContinue
    foreach ($k in $before.Keys) { Set-Item "env:$k" $before[$k] }
    if (Test-Path -LiteralPath $temp) { Remove-Item -LiteralPath $temp -Recurse -Force }
}

if ($problems.Count) { $problems | ForEach-Object { Write-Output "DRIFT  $_" }; exit 1 }
Write-Output "linux parity: $($scenarios.Count)$(if ($Only) { " of $all" }) simulated PCs (play and prepare), $($keys.Count) launcher keys: the same as Windows"
