[CmdletBinding()]
# VIctory Bogdy 3.1.1 Deluxe: starts victory-amd.exe (the engine with VIctory Bogdy's AMD layer) for the
# AMD launcher and by hand. It takes the launcher's arguments of the earlier betas; those that belonged
# to the old engine are accepted and have no effect here (the F10 menu in the game holds the picture
# options now, in its own settings file beside the saves).
param([string]$GameDirectory, [string]$Executable, [string]$LogDirectory,
    # Test runs: other data (saves, settings) and cache folders than the player's own.
    [string]$DataDirectory, [string]$CacheDirectory,
    [ValidateSet('series-x','series-s')][string]$Console='series-x',
    [switch]$SkipPreparation,
    [ValidateSet('baseline','portable')][string]$PerformanceProfile='portable',
    [switch]$FsrUpscale, [switch]$FsrFrameGeneration, [switch]$FrameGenerationStartOff, [switch]$FsrFallback,
    [ValidateRange(50,97)][Nullable[int]]$TextureRoomPercent,
    [ValidateRange(0,8192)][Nullable[int]]$TextureTargetReserveMB,
    [ValidateSet('default','1080p-to-1440p','native-1440p','1080p-fsr')][string]$Picture='default',
    [switch]$NoConsole, [switch]$Intro,
    [switch]$KeepUploadArenas,
    [switch]$PrecreateMipTextures,
    [switch]$DeduplicateMipUploads,
    [switch]$BatchMipBarriers,
    [switch]$IndexMipUploads,
    [switch]$YieldReadyThreads,
    [switch]$FlushDenormals,
    [switch]$TextureLevelsLog,
    [switch]$MemoryLog,
    [ValidateSet('default','detail','detail-and-streaming','max-distance','model-distance','model-distance-max','far-levels','far-levels-max','far-textures-only','model-distance-only')][string]$TextureProfile='default',
    # Comparison runs only. (No comments inside this ValidateSet: the AMD launcher reads its names from the text.)
    [ValidateSet('none','wave64','threads-default','feed-unlocked','pager-backoff','detile-bands','arena-keep','cpu-pack','reverb-bypass','mip-bias-auto','tree-lod','skyline-lod','no-speed-drop','hang-retreat')][string]$Experiment='none'
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$root = Split-Path $PSScriptRoot -Parent

# V2.7: clear messages where a start used to end with a bare code or a wrong one (shared with PREPARE_AMD.ps1:
# START_CHECKS_AMD.ps1, which also names the exit codes). Exit codes 20-25 come from the engine (named after it ends,
# Get-BogdyExitExplanation).
$startChecks = Join-Path $PSScriptRoot 'START_CHECKS_AMD.ps1'
if (Test-Path -LiteralPath $startChecks -PathType Leaf) { . $startChecks }
if (-not (Get-Command Get-BogdyText -ErrorAction Ignore)) {
    function Get-BogdyText([string]$Es, [string]$En) { $En }
    function Write-BogdyStartBlock([string]$Text) { Write-Host $Text -ForegroundColor Red }
}
# VICTORY-SCRIPT-SET: 2.8.0
# V2.8 (issue #208): this folder's start scripts must all be of this version (ENV_AMD.ps1 says why). Checked before
# ENV_AMD.ps1 is loaded, and its functions after. VICTORY_MIXED_SCRIPTS_OK=1 skips both (tests only).
$playScriptSet = '2.8.0'
if ($env:VICTORY_MIXED_SCRIPTS_OK -ne '1') {
    $mixed = foreach ($name in 'ENV_AMD.ps1', 'START_CHECKS_AMD.ps1') {
        $path = Join-Path $PSScriptRoot $name
        $set = if (Test-Path -LiteralPath $path -PathType Leaf) {
            $line = Get-Content -LiteralPath $path -TotalCount 80 | Where-Object { $_ -match '^# VICTORY-SCRIPT-SET: (\S+)\s*$' } | Select-Object -First 1
            if ($line -and $line -match '^# VICTORY-SCRIPT-SET: (\S+)') { $Matches[1] } else { 'older than 2.8.0' }
        } else { 'missing' }
        if ($set -ne $playScriptSet) { "$name ($set)" }
    }
    if ($mixed) {
        Write-BogdyStartBlock (Get-BogdyText "Instalacion mezclada: los scripts de esta carpeta no son de la misma version (PLAY_AMD.ps1 es $playScriptSet; distintos: $($mixed -join ', ')). Reinstala esta version desde el launcher (o descomprime de nuevo el ZIP completo en una carpeta vacia)." `
            "Mixed install: the scripts in this folder are not of the same version (PLAY_AMD.ps1 is $playScriptSet; different: $($mixed -join ', ')). Reinstall this version from the launcher (or extract the whole ZIP again into an empty folder).")
        exit 32
    }
}
# After the game ends: what its exit code means (the engine's own codes; others: none), the engine's last 'Error:' line,
# and the run's 'notice:' lines (what the layer went without on this PC: mesh shaders, ray tracing tier 1.1...).
function Get-BogdyExitExplanation([long]$Code) {
    switch ($Code) {
        20 { Get-BogdyText 'La tarjeta grafica de este PC no tiene lo que el juego necesita (Direct3D 12 con nivel 12_0, Shader Model 6.6 y barreras mejoradas; en AMD, una Radeon RX 6000 o posterior). Instala el driver mas reciente de tu tarjeta; si sigue igual, esta tarjeta no es compatible.' `
            "This PC's graphics card lacks what the game needs (Direct3D 12 with feature level 12_0, Shader Model 6.6 and enhanced barriers; for AMD, a Radeon RX 6000 or newer). Install your card's newest driver; if it stays the same, this card is not supported." }
        21 { Get-BogdyText 'Faltan, o no son los de esta version, los archivos de Direct3D 12 que van junto al programa (carpeta D3D12, D3D12Core.dll). Descomprime de nuevo el ZIP completo, con sus carpetas.' `
            'The Direct3D 12 files beside the program (the D3D12 folder, D3D12Core.dll) are missing or not the ones of this version. Extract the whole ZIP again, with its folders.' }
        22 { Get-BogdyText 'No hay ninguna tarjeta grafica que pueda crear un dispositivo Direct3D 12 (solo el adaptador de software de Windows, o un driver que no funciona). Instala el driver de tu tarjeta grafica desde la web de su fabricante.' `
            "No graphics card could make a Direct3D 12 device (only Windows' software adapter, or a driver that does not work). Install your graphics card's driver from its maker's site." }
        23 { Get-BogdyText 'El ejecutable del juego (game_scarlett_master.exe) no es una version que esta version de VIctory Bogdy conozca, asi que el juego no puede arrancar. Usa la version del juego que admite esta version, o una version de VIctory Bogdy hecha para la tuya.' `
            "The game's executable (game_scarlett_master.exe) is not a build this version of VIctory Bogdy knows, so the game cannot start. Use the game version this release supports, or a VIctory Bogdy release made for yours." }
        24 { Get-BogdyText 'La imagen del juego no pudo adaptarse al nuevo tamano o formato de la ventana (la cadena de intercambio fallo una y otra vez durante 10 segundos o mas), asi que el juego se cerro en vez de quedarse con la imagen congelada. Suele pasar al cambiar de resolucion, de monitor o de modo HDR: vuelve a abrir el juego; si se repite, actualiza el driver de la tarjeta grafica.' `
            "The game's picture could not follow the window's new size or format (the swap chain failed again and again for 10 seconds or more), so the game closed instead of staying on a frozen picture. It usually follows a change of resolution, monitor or HDR mode: start the game again; if it happens again, update your graphics card's driver." }
        25 { Get-BogdyText 'VICTORY BOGDY ES SOLO AMD. Si quieres jugar con NVIDIA, prueba nuestro port VIctory Suspect en nuestra web: https://git.victorybogdy.com/victory-bogdy/victory-suspect' `
            'VICTORY BOGDY IS AMD ONLY. If you want to play on NVIDIA, try our VIctory Suspect port on our website: https://git.victorybogdy.com/victory-bogdy/victory-suspect' }
        default { $null }
    }
}
function Get-BogdyLastError([string]$Log) {
    if (-not (Test-Path -LiteralPath $Log -PathType Leaf)) { return $null }
    $line = Get-Content -LiteralPath $Log -Tail 400 | Where-Object { $_ -match '^Error: ' } | Select-Object -Last 1
    if ($line) { return $line.Substring(7).Trim() }
    return $null
}
# Only the log's start and end are read (the start's notices come with the device, within the first ~10 KB of the V2.6
# logs; the session's at the end; a long run's log has hundreds of MB in between): the first $HeadBytes and the last $TailBytes, cut at whole lines.
function Get-BogdyRunNotices([string]$Log, [int]$HeadBytes = 512KB, [int]$TailBytes = 256KB) {
    if (-not (Test-Path -LiteralPath $Log -PathType Leaf)) { return @() }
    $stream = [IO.File]::Open($Log, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::ReadWrite)
    try {
        $length = $stream.Length
        $readAt = {
            param([long]$From, [int]$Count)
            $buffer = [byte[]]::new($Count)
            $stream.Position = $From
            $done = 0
            while ($done -lt $Count) { $got = $stream.Read($buffer, $done, $Count - $done); if ($got -le 0) { break }; $done += $got }
            [Text.Encoding]::UTF8.GetString($buffer, 0, $done)
        }
        if ($length -le [long]$HeadBytes + $TailBytes) { $text = & $readAt 0 ([int]$length) }
        else {
            $head = & $readAt 0 $HeadBytes
            $tail = & $readAt ($length - $TailBytes) $TailBytes
            $text = $head.Substring(0, $head.LastIndexOf("`n") + 1) + $tail.Substring($tail.IndexOf("`n") + 1)
        }
    } finally { $stream.Dispose() }
    $seen = [System.Collections.Generic.List[string]]::new()
    foreach ($m in [regex]::Matches($text, '(?m)notice: ([^\r\n]+)')) {
        $line = ($m.Groups[1].Value -replace '\x1b\[[0-9;]*m', '').Trim()
        if ($line -and -not $seen.Contains($line)) { $seen.Add($line) }
    }
    return @($seen)
}
# V2.7 (START_CHECKS_AMD.ps1): a 32-bit PowerShell (code 31) and a processor without x86-64-v3 (0xC000001D), said plainly.
$block = if (Get-Command Get-BogdyThisPowerShellBlock -ErrorAction Ignore) { Get-BogdyThisPowerShellBlock }
if ($block) { Write-BogdyStartBlock $block; exit $BogdyPowerShellExitCode }

if ([string]::IsNullOrWhiteSpace($Executable)) { $Executable = Join-Path $root 'victory-amd.exe' }
if (!(Test-Path -LiteralPath $Executable -PathType Leaf)) { throw "victory-amd.exe not found: $Executable" }
$block = if (Get-Command Get-BogdyThisCpuBlock -ErrorAction Ignore) { Get-BogdyThisCpuBlock $Executable }
if ($block) { Write-BogdyStartBlock $block; exit $BogdyCpuExitCode }
# V2.1: the program's own files (fsr\, D3D12\D3D12Core.dll, SDL3.dll) and the Visual C++ runtime: fetched from their makers
# when missing (pinned SHA-256), or said clearly. VICTORY_NO_AUTO_DEPS=1 only reports.
$depsCheck = Join-Path $PSScriptRoot 'CHECK_DEPS_AMD.ps1'
if (Test-Path -LiteralPath $depsCheck -PathType Leaf) {
    & $depsCheck -Root $root
    if ($LASTEXITCODE -ne 0) { throw 'Missing files / Faltan archivos: see the messages above / mira los mensajes de arriba.' }
}
if ([string]::IsNullOrWhiteSpace($GameDirectory)) { $GameDirectory = $env:VICTORY_GAME_DIR }
if ([string]::IsNullOrWhiteSpace($GameDirectory)) {
    # The folder the launcher already knows (its wizard saved it), so a direct start does not ask again.
    $launcherConfig = Join-Path $env:LOCALAPPDATA 'VIctoryBogdy\launcher\config.json'
    if (Test-Path -LiteralPath $launcherConfig -PathType Leaf) {
        try { $saved = (Get-Content -LiteralPath $launcherConfig -Raw | ConvertFrom-Json).game_dir } catch { $saved = $null }
        if ($saved -and (Test-Path -LiteralPath (Join-Path $saved 'game_scarlett_master.exe') -PathType Leaf)) { $GameDirectory = $saved }
    }
}
if ([string]::IsNullOrWhiteSpace($GameDirectory)) { $GameDirectory = Read-Host 'Folder containing your authorized local game installation' }
$title = Join-Path (Get-Item -LiteralPath $GameDirectory -ErrorAction Stop).FullName 'game_scarlett_master.exe'
if (!(Test-Path -LiteralPath $title -PathType Leaf)) { throw "game_scarlett_master.exe is not in $GameDirectory" }
foreach ($running in 'victory-amd','game_scarlett_master') {
    if (Get-Process $running -ErrorAction SilentlyContinue) { throw 'The game is already running.' }
}

$home_ = Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'VIctoryBogdy'
if ([string]::IsNullOrWhiteSpace($LogDirectory)) { $LogDirectory = Join-Path $home_ 'amd-preload-v1\logs' }
# Without -CacheDirectory (the .cmd files), the folder chosen in the launcher.
if ([string]::IsNullOrWhiteSpace($CacheDirectory)) {
    $note = Join-Path $home_ 'launcher-cache-dir.txt'
    if (Test-Path -LiteralPath $note) {
        $chosen = (Get-Content -LiteralPath $note -Raw).Trim()
        if ($chosen -and (Split-Path $chosen -Leaf) -eq 'bogdy-cache' -and (Test-Path -LiteralPath (Split-Path $chosen -Parent))) { $CacheDirectory = $chosen }
    }
}
$cache = if ([string]::IsNullOrWhiteSpace($CacheDirectory)) { Join-Path $home_ 'bogdy-cache' } else { $CacheDirectory }
# The saves and the F10 menu's settings file: the same data folder as the earlier betas (the launcher's
# save manager works on it).
$data = if ([string]::IsNullOrWhiteSpace($DataDirectory)) { Join-Path $home_ 'data' } else { $DataDirectory }
New-Item -ItemType Directory -Force $LogDirectory, $cache, $data | Out-Null

# The engine environment, the same as PREPARE_AMD.ps1 sets (ENV_AMD.ps1): the switches that shape the
# pipelines are part of the warm manifest's identity, so the first start reuses what PREPARE made.
# The caller's BOGDY_* that the engine reads are kept (issue #170); AMD-only values only on an AMD card.
. (Join-Path $PSScriptRoot 'ENV_AMD.ps1')
# V2.8 (#208): every function of ENV_AMD.ps1 this script calls is there (a mixed install fails here, said plainly).
if ($env:VICTORY_MIXED_SCRIPTS_OK -ne '1') {
    $missing = @('Set-BogdyEngineEnvironment', 'Get-BogdyRamBytes', 'Get-BogdySavedSetting', 'Get-BogdyPictureMode', 'Use-BogdySlabReuseFallback',
        'Register-BogdySlabReuseHang', 'Add-BogdyLogNote' | Where-Object { -not (Get-Command $_ -ErrorAction Ignore) })
    if ($missing.Count) {
        Write-BogdyStartBlock (Get-BogdyText "Instalacion mezclada: a ENV_AMD.ps1 le faltan funciones que usa PLAY_AMD.ps1 ($($missing -join ', ')). Reinstala esta version desde el launcher." `
            "Mixed install: ENV_AMD.ps1 lacks functions PLAY_AMD.ps1 uses ($($missing -join ', ')). Reinstall this version from the launcher.")
        exit 32
    }
}
$vendor = Set-BogdyEngineEnvironment -Root $root -Cache $cache -Data $data -GameDirectory (Split-Path -Parent $title) -TextureRoomPercent $TextureRoomPercent -TextureProfile $TextureProfile
# Test switches of the earlier engine that this one does not read (CHECK_SWITCHES.ps1 checks every BOGDY_
# this script sets): accepted so the launcher's arguments keep working, and said to have no effect.
$noEffect = [System.Collections.Generic.List[string]]::new()
if ($TextureProfile -ne 'default') {
    # The mip bias of the test profiles is set by ENV_AMD.ps1 (the same for PREPARE).
    if ($TextureProfile -ne 'detail') { $noEffect.Add("-TextureProfile $TextureProfile (distances, upload dedup)") }
}
# The launcher's VRAM reserve: V2.1 took it and set nothing either; the engine sizes its own free reserve
# (a sixteenth of the budget, 256 MB to 1 GB). The texture room is the target (ENV_AMD.ps1).
if ($null -ne $TextureTargetReserveMB) { $noEffect.Add("-TextureTargetReserveMB $TextureTargetReserveMB (the engine sizes its own reserve)") }
foreach ($s in @(@($BatchMipBarriers, '-BatchMipBarriers'), @($IndexMipUploads, '-IndexMipUploads'), @($DeduplicateMipUploads, '-DeduplicateMipUploads'),
        @($KeepUploadArenas, '-KeepUploadArenas'), @($PrecreateMipTextures, '-PrecreateMipTextures'), @($YieldReadyThreads, '-YieldReadyThreads'))) {
    if ($s[0]) { $noEffect.Add($s[1]) }
}

# Diagnostics build only: log, every report, the bound texture views drawn coarser than the title asks.
if ($TextureLevelsLog) {
    $env:BOGDY_LOG = 'info,bogdy_gpu::texlevels=debug'
    Write-Host 'Texture diagnostics: texture levels lines in the log'
}

# Measuring run: the layer's memory line every 30 s.
if ($MemoryLog) {
    $env:BOGDY_LOG = if ($env:BOGDY_LOG) { "$env:BOGDY_LOG,bogdy_gpu::hostmem=debug" } else { 'info,bogdy_gpu::hostmem=debug' }
    Write-Host 'Memory diagnostics: memory line in the log'
}

# V2.1 (GPU hangs #127/#138/#123: no report named the command, DRED was off): after a start that ended in
# a GPU hang, the next start turns on device-removed data (DRED) once, so the log names the command.
$dredMarker = Join-Path $LogDirectory 'gpu-hang-dred-next.txt'
if (Test-Path -LiteralPath $dredMarker -PathType Leaf) {
    $env:BOGDY_D3D12_DRED = '1'
    Write-Host "The last start ended in a GPU hang ($((Get-Content -LiteralPath $dredMarker -TotalCount 1))): DRED on for this start"
    Remove-Item -LiteralPath $dredMarker -Force -ErrorAction SilentlyContinue
}
# V2.6 safety net (AMD only; ENV_AMD.ps1): after a GPU hang with BOGDY_COPY_SLAB_REUSE on, the next 3 starts run with
# BOGDY_COPY_SLAB_REUSE=0 (runtime-only: the prepared cache stays), then as before. No count file: nothing changes.
$slabNote = Use-BogdySlabReuseFallback -LogDirectory $LogDirectory -Vendor $vendor
# V2.6 (opt-in, -Experiment hang-retreat; GPU hangs #12/#15/#31 had the card's memory at 80-95% of its budget, #17 at 65%, so this is a
# precaution and not a proven fix): from a start that ended in a GPU hang until a start that ends cleanly, the card-memory target
# is 75% of the budget instead of 88% (BOGDY_AMD_VRAM_PCT, only if the caller has not set one). V3.1 Deluxe: since V3.0 a
# vram_target saved in settings.ini wins over both variables, so it is forced for this start too; a lower one stays.
$retreatMarker = Join-Path $LogDirectory 'gpu-hang-retreat.txt'
if ($Experiment -eq 'hang-retreat' -and (Test-Path -LiteralPath $retreatMarker -PathType Leaf) -and [string]::IsNullOrWhiteSpace($env:BOGDY_AMD_VRAM_PCT)) {
    $env:BOGDY_AMD_VRAM_PCT = '75'
    # ENV_AMD.ps1 may already have set BOGDY_VRAM_TARGET_PCT (88, or the texture room), which the engine reads first: lower it too, never raise it.
    $retreatTo = 75
    if ("$env:BOGDY_VRAM_TARGET_PCT" -match '^\s*(\d{1,3})\s*$') { $retreatTo = [Math]::Min(75, [int]$Matches[1]) }
    $env:BOGDY_VRAM_TARGET_PCT = "$retreatTo"
    if ([string]::IsNullOrWhiteSpace($env:VICTORY_FORCE_VRAM_TARGET)) {
        $savedTarget = "$(Get-BogdySavedSetting -Data $data -Key 'vram_target')"
        if ($savedTarget -notmatch '^(\d{1,3})%?$' -or [int]$Matches[1] -gt $retreatTo) { $env:VICTORY_FORCE_VRAM_TARGET = "$retreatTo%"; $retreatSays = "card memory target $retreatTo% for this start" }
        else { $retreatSays = "card memory target: the $savedTarget saved in settings.ini stays, it is no higher than the retreat's $retreatTo%" }
    }
    # The caller's own forced value: the engine takes 50 to 95, with or without %.
    elseif ($env:VICTORY_FORCE_VRAM_TARGET -match '^\s*(\d{1,3})\s*%?\s*$' -and [int]$Matches[1] -ge 50 -and [int]$Matches[1] -le 95) {
        $retreatSays = if ([int]$Matches[1] -gt $retreatTo) { "no effect: your VICTORY_FORCE_VRAM_TARGET=$env:VICTORY_FORCE_VRAM_TARGET wins over the retreat's $retreatTo%" }
            else { "card memory target: your VICTORY_FORCE_VRAM_TARGET=$env:VICTORY_FORCE_VRAM_TARGET stays, it is no higher than the retreat's $retreatTo%" }
    }
    else { $retreatSays = "your VICTORY_FORCE_VRAM_TARGET=$env:VICTORY_FORCE_VRAM_TARGET is left as it is; it names no share from 50% to 95%, so a vram_target in settings.ini may win over the retreat's $retreatTo%" }
    Write-Host "Hang retreat (-Experiment hang-retreat, `"GPU hang retreat`"): the last start ended in a GPU hang and none ended cleanly since: $retreatSays"
}
if ($FlushDenormals) {
    $env:BOGDY_DENORMALS = 'flush'
}

switch ($Experiment) {
    'reverb-bypass' { $env:BOGDY_REVERB_BYPASS = '1' }
    # V2.3: finer road and ground textures are not lowered while driving fast (A/B, not tried in game).
    'no-speed-drop' { $env:BOGDY_NO_SPEED_DROP = '1' }
    'wave64' { Remove-Item env:BOGDY_HOST_MAX_WAVE -ErrorAction SilentlyContinue }
    'threads-default' { Remove-Item env:BOGDY_PRELOAD_THREADS -ErrorAction SilentlyContinue }
    'arena-keep' { $env:BOGDY_ARENA_KEEP = '256' }
    'cpu-pack' { $env:BOGDY_ARENA_KEEP = '256'; $noEffect.Add('-Experiment cpu-pack (all but its arena keep)') }
    { $_ -in 'feed-unlocked','pager-backoff','detile-bands','mip-bias-auto','tree-lod','skyline-lod' } { $noEffect.Add("-Experiment $_") }
}
if ($noEffect.Count) { Write-Host "No effect in this engine: $($noEffect -join ', ')" }

# The F10 menu's console profile (picture_mode in the settings file beside the saves, or VICTORY_PICTURE_MODE)
# decides the console, as beta22's saved picture did; 'default' (custom) leaves -Console as given.
$pictureMode = if (Get-BogdyPictureMode -Name $env:VICTORY_FORCE_PICTURE_MODE) { "$env:VICTORY_FORCE_PICTURE_MODE".Trim() } else { $env:VICTORY_PICTURE_MODE }
if ([string]::IsNullOrWhiteSpace($pictureMode)) { $pictureMode = "$(Get-BogdySavedSetting -Data $data -Key 'picture_mode')" }
$pictureConsole = switch -Regex ($pictureMode) {
    '^(series-s-fsr|series-s)$' { 'series-s' }
    '^(1080p-to-1440p|1080p-fsr|native-1440p|series-x)$' { 'series-x' }
    default { $null }
}
if ($pictureConsole -and $pictureConsole -ne $Console) {
    Write-Host "Picture mode $pictureMode (F10 menu): Xbox $(if ($pictureConsole -eq 'series-x') { 'Series X' } else { 'Series S' }) instead of -Console $Console."
    $Console = $pictureConsole
}

$log = Join-Path $LogDirectory ((Get-Date -Format yyyyMMdd-HHmmss-fff) + '-' + [guid]::NewGuid().ToString('N').Substring(0,8) + '-runtime.log')
$pictureNote = $(if ($Console -eq 'series-x') { 'series-x' } else { 'series-s' })
[ordered]@{ Engine = 'bogdy'; Console = $Console; Picture = $pictureNote; Experiment = $Experiment
    Notes = 'Private launch metadata. No FPS inferred.' } |
    ConvertTo-Json | Set-Content -LiteralPath ($log + '.launch.json') -Encoding utf8

# Streamed-memory budget sized to the card (v1.0.1: 6-8 GB cards ran out of card memory in the world,
# then the water readback stopped the game, 0xC0000409 WaterTarget). 8 GB or less: 2500 MB, 6 GB or
# less: 2000 MB; larger cards keep the title's own. VICTORY_STREAM_BUDGET_MB=<MB> sets it, =0 keeps
# the title's own on any card.
function Get-CardMemoryMB {
    $largest = 0L
    $class = 'HKLM:\SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}'
    foreach ($key in (Get-ChildItem -LiteralPath $class -ErrorAction SilentlyContinue)) {
        $value = $null
        try { $value = Get-ItemPropertyValue -LiteralPath $key.PSPath -Name 'HardwareInformation.qwMemorySize' -ErrorAction Stop } catch { continue }
        if ($value -is [byte[]]) { $value = [BitConverter]::ToInt64($value, 0) }
        if ($value -and [int64]$value -gt $largest) { $largest = [int64]$value }
    }
    [int64]($largest / 1MB)
}
$streamBudget = $null
if ($env:VICTORY_STREAM_BUDGET_MB -match '^\s*\d+\s*$') {
    if ([int]$env:VICTORY_STREAM_BUDGET_MB -gt 0) { $streamBudget = [int]$env:VICTORY_STREAM_BUDGET_MB }
} elseif ($vendor -eq 'AMD') {
    $cardMB = Get-CardMemoryMB
    if ($cardMB -gt 0 -and $cardMB -le 6656) { $streamBudget = 2000 }
    elseif ($cardMB -gt 6656 -and $cardMB -le 8704) { $streamBudget = 2500 }
    if ($cardMB -gt 0) { Write-Host "Card memory: $cardMB MB; stream budget: $(if ($streamBudget) { "$streamBudget MB" } else { "the title's own" })" }
}
# VRAM saving (kept mips 1024 MB, target 88%) is set by ENV_AMD.ps1 on AMD cards.
# The launcher's texture room (-TextureRoomPercent) is set by ENV_AMD.ps1, the same for PREPARE.
# V2.3 (pop-in; game files and decoded cache on a SATA SSD): with 32 GB of RAM or more on AMD, the ranges
# the title reads are read ahead into Windows' file cache (the first run records them, later runs read
# ahead; stops under 4 GB free). VICTORY_PREFETCH=0 turns it off; BOGDY_DSTORAGE_PREFETCH_MB wins.
if ($vendor -eq 'AMD' -and "$env:VICTORY_PREFETCH" -notmatch '^\s*0\s*$' -and [string]::IsNullOrWhiteSpace($env:BOGDY_DSTORAGE_PREFETCH_MB)) {
    $ram = Get-BogdyRamBytes
    if ($ram -and [Math]::Round($ram / 1GB) -ge 32) {
        $env:BOGDY_DSTORAGE_PREFETCH_MB = '6144'
        Write-Host 'Read-ahead: 6144 MB of the game files into the file cache (VICTORY_PREFETCH=0: off)'
    }
}
# The card memory budget the layer goes by (VICTORY_CARD_BUDGET_MB, MB; lower than the system's only).
$cardBudget = $null
if ("$env:VICTORY_CARD_BUDGET_MB" -match '^\s*\d+\s*$' -and [int]$env:VICTORY_CARD_BUDGET_MB -ge 1024) {
    $cardBudget = [int]$env:VICTORY_CARD_BUDGET_MB
    Write-Host "Card budget: $cardBudget MB"
}
$arguments = @('run', "`"$title`"", '--execute', '--console', $Console)
if ($streamBudget) { $arguments += @('--stream-budget', "$streamBudget") }
if ($cardBudget) { $arguments += @('--card-budget', "$cardBudget") }
$arguments += '--'
# Issue #87: an explicit "off" keeps the title's intro (no -skipToIIS). V3.1 Deluxe: asked in the engine's own order since
# V3.0: VICTORY_FORCE_SKIP_INTRO (this start), then skip_intro in settings.ini, then VICTORY_SKIP_INTRO. 'default' and
# no value start as before.
$introKept = [bool]$Intro
if (-not $introKept) {
    $skipAsked = "$env:VICTORY_FORCE_SKIP_INTRO"
    if ($skipAsked.Trim() -in '', 'default') { $skipAsked = "$(Get-BogdySavedSetting -Data $data -Key 'skip_intro')" }
    if ($skipAsked.Trim() -in '', 'default') { $skipAsked = "$env:VICTORY_SKIP_INTRO" }
    if ($skipAsked -match '^\s*(0|off|false|no)\s*$') { $introKept = $true; Write-Host 'Intro: kept (skip_intro = off)' }
}
if (!$introKept) { $arguments += '-skipToIIS' }
# V2.6 (AMD only, a note and nothing else): other programs holding more than 1 GB of the card's own memory (a browser or
# Discord with hardware acceleration took 2 GB in a test run; the game's budget was 1.5 GB smaller and textures were
# dropped). Names and MB of the card's processes from Windows' GPU counters, the desktop compositor left out. Never
# changes the environment or the arguments, never stops the start: any failure, or more than 4 s, and it says nothing.
function Show-BogdyOtherCardMemory {
    try {
        $procs = @(Get-Process -ErrorAction Stop)
        if ($procs.Count -eq 0) { return }
        $names = @{}
        foreach ($p in $procs) { $names[[int]$p.Id] = $p.ProcessName }
        $ps = [PowerShell]::Create()
        $null = $ps.AddCommand('Get-Counter').AddParameter('Counter', '\GPU Process Memory(*)\Dedicated Usage').AddParameter('ErrorAction', 'SilentlyContinue')
        $async = $ps.BeginInvoke()
        if (-not $async.AsyncWaitHandle.WaitOne(4000)) { $null = $ps.BeginStop($null, $null); return }
        $samples = @(foreach ($set in $ps.EndInvoke($async)) { $set.CounterSamples })
        $ps.Dispose()
        # pid_<pid>_luid_<hi>_<lo>_phys_<n>: the card is the adapter that holds the most (an integrated GPU holds little).
        $rows = @(foreach ($s in $samples) {
            if ($s.InstanceName -match '^pid_(\d+)_luid_(0x[0-9a-f]+_0x[0-9a-f]+)_phys') {
                [pscustomobject]@{ Pid = [int]$Matches[1]; Card = $Matches[2]; Bytes = [double]$s.CookedValue }
            }
        })
        if ($rows.Count -eq 0) { return }
        $card = ($rows | Group-Object Card | Sort-Object { ($_.Group | Measure-Object Bytes -Sum).Sum } -Descending | Select-Object -First 1).Name
        $byName = @{}
        foreach ($r in $rows) {
            if ($r.Card -ne $card -or $r.Bytes -le 0 -or -not $names.ContainsKey($r.Pid)) { continue }
            $n = $names[$r.Pid]
            if ($n -in 'dwm', 'csrss', 'System', 'Idle', 'victory-amd', 'game_scarlett_master') { continue }
            $byName[$n] = $(if ($byName.ContainsKey($n)) { $byName[$n] } else { 0 }) + $r.Bytes
        }
        $totalMB = [Math]::Round((($byName.Values | Measure-Object -Sum).Sum) / 1MB)
        if ($totalMB -le 1024) { return }
        $top = @($byName.GetEnumerator() | Sort-Object Value -Descending | Where-Object { $_.Value -ge 32MB } | Select-Object -First 6 |
            ForEach-Object { "$($_.Key) ($([Math]::Round($_.Value / 1MB)) MB)" })
        Write-Host "Aviso: otros programas ocupan $totalMB MB de la memoria de la tarjeta: $($top -join ', ')." -ForegroundColor Yellow
        Write-Host 'El juego tendra menos memoria y puede descartar texturas. Cierralos (o quitales la aceleracion por hardware) antes de jugar. El juego arranca igual.' -ForegroundColor Yellow
    } catch { }
}
if ($vendor -eq 'AMD') { Show-BogdyOtherCardMemory }
Write-Host "BY BOGDY 6 PC EDITION (3.1.1 Deluxe): Xbox Series $(if ($Console -eq 'series-x') { 'X' } else { 'S' })"
Write-Host 'The first start makes every pipeline before the game takes input: wait for the count at the top to finish.'
Write-Host "Log: $log"
$process = Start-Process -FilePath $Executable -ArgumentList $arguments -WorkingDirectory $root -NoNewWindow -PassThru `
    -RedirectStandardOutput ($log + '.stdout.log') -RedirectStandardError $log
$null = $process.Handle
$process.WaitForExit()
Write-Host "exit $($process.ExitCode)"
# The exit code beside the log (v1.0.1: a run ended with nothing logged). No file at all means
# this window was closed too (the console's close ends both). 1 with no crash: Task Manager or
# another TerminateProcess; 0xC000013A: Ctrl+C / console close; 0xC0000409: fail-fast.
$code = $process.ExitCode
try {
    [ordered]@{
        ExitCode = $code
        ExitCodeHex = ('0x{0:X8}' -f ($code -band 0xFFFFFFFFL))
        Ended = (Get-Date).ToUniversalTime().ToString('o')
    } | ConvertTo-Json | Set-Content -LiteralPath ($log + '.exit.json') -Encoding utf8
} catch { Write-Host "exit code not written: $_" }
# The safety net's own starts say so at the end of their log too.
if ($slabNote) { Add-BogdyLogNote -Log $log -Text $slabNote }
# A GPU hang (device removed / DEVICE_HUNG, or the title's watchdog after no frame for 20 s): mark the next
# start for DRED (above). Not after a clean exit or a console close.
if ($code -ne 0 -and ($code -band 0xFFFFFFFFL) -ne 0xC000013AL -and (Test-Path -LiteralPath $log -PathType Leaf)) {
    try {
        $hang = Get-Content -LiteralPath $log -Tail 3000 | Select-String -Pattern 'host GPU device removed|DXGI_ERROR_DEVICE_HUNG|stall: no frame begun' | Select-Object -Last 1
        if ($hang) {
            "$(Split-Path -Leaf $log): $($hang.Line.Trim())" | Set-Content -LiteralPath $dredMarker -Encoding utf8
            Write-Host 'GPU hang found in the log: the next start turns on DRED to name the command.'
            if ($Experiment -eq 'hang-retreat') { Set-Content -LiteralPath $retreatMarker -Value (Split-Path -Leaf $log) -Encoding utf8 }
            # V2.6 safety net (ENV_AMD.ps1): the next 3 starts without reused copy ranges, if this one had them on.
            try { Register-BogdySlabReuseHang -LogDirectory $LogDirectory -Log $log -Vendor $vendor -ForcedOff ([bool]$slabNote) -Asked "$env:BOGDY_COPY_SLAB_REUSE" -Hang $hang.Line }
            catch { Write-Host "Red de seguridad: el cuelgue no se pudo anotar ($_)" }
        }
    } catch { Write-Host "GPU hang check skipped: $_" }
}
if ($code -eq 0 -and $Experiment -eq 'hang-retreat') { Remove-Item -LiteralPath $retreatMarker -Force -ErrorAction SilentlyContinue }
# V2.7: what the end means, in the console window (it never stops anything, and the exit code stays the engine's).
try {
    $notices = @(Get-BogdyRunNotices $log)
    if ($notices.Count -gt 0) {
        Write-Host (Get-BogdyText 'Avisos de esta partida (el juego funciono sin esto en este PC):' 'Notices of this run (what the game went without on this PC):') -ForegroundColor Yellow
        foreach ($n in $notices) { Write-Host "  - $n" -ForegroundColor Yellow }
    }
    if ($code -ne 0) {
        $meaning = Get-BogdyExitExplanation $code
        if ($meaning) { Write-BogdyStartBlock $meaning }
        $lastError = Get-BogdyLastError $log
        if ($lastError) { Write-Host "$(Get-BogdyText 'Detalle' 'Detail'): $lastError" }
    }
} catch { }
exit $process.ExitCode
