[CmdletBinding()]
# VIctory Bogdy V2.6: makes, without the game, every shader translation and pipeline the game
# made in earlier starts (the list in <cache>\pipelines), so that the next start finds them all in its
# caches: the translations (<cache>\shaders), the pipelines' blobs (<cache>\pipelines\blobs) and the
# AMD driver's own shader cache. Same folders and BOGDY_ switches as PLAY_AMD.ps1 (ENV_AMD.ps1; a different
# switch makes a different manifest and the game would not reuse the entries).
param([string]$Executable, [string]$GameDirectory, [string]$CacheDirectory, [string]$LogDirectory, [string]$DataDirectory,
    [ValidateSet('none','wave64','threads-default')][string]$Experiment='none',
    # The same texture choices as PLAY_AMD.ps1 (part of the pipeline manifest identity); unset = the launcher's env.
    [ValidateRange(50,97)][Nullable[int]]$TextureRoomPercent,
    [ValidateSet('','default','detail','detail-and-streaming','max-distance','model-distance','model-distance-max','far-levels','far-levels-max','far-textures-only','model-distance-only')][string]$TextureProfile
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$root = Split-Path $PSScriptRoot -Parent
# V2.7: the same start checks as PLAY_AMD.ps1 (START_CHECKS_AMD.ps1; without it, none): a 32-bit PowerShell (code 31)
# and a processor without x86-64-v3 (0xC000001D), said plainly.
$startChecks = Join-Path $PSScriptRoot 'START_CHECKS_AMD.ps1'
if (Test-Path -LiteralPath $startChecks -PathType Leaf) { . $startChecks }
# VICTORY-SCRIPT-SET: 2.8.0
# V2.8 (issue #208): this folder's start scripts must all be of this version (ENV_AMD.ps1 says why); checked before
# ENV_AMD.ps1 is loaded, and its function after. VICTORY_MIXED_SCRIPTS_OK=1 skips both (tests only).
$prepareScriptSet = '2.8.0'
if ($env:VICTORY_MIXED_SCRIPTS_OK -ne '1') {
    $mixed = foreach ($name in 'ENV_AMD.ps1', 'START_CHECKS_AMD.ps1') {
        $path = Join-Path $PSScriptRoot $name
        $set = if (Test-Path -LiteralPath $path -PathType Leaf) {
            $line = Get-Content -LiteralPath $path -TotalCount 80 | Where-Object { $_ -match '^# VICTORY-SCRIPT-SET: (\S+)\s*$' } | Select-Object -First 1
            if ($line -and $line -match '^# VICTORY-SCRIPT-SET: (\S+)') { $Matches[1] } else { 'older than 2.8.0' }
        } else { 'missing' }
        if ($set -ne $prepareScriptSet) { "$name ($set)" }
    }
    if ($mixed) {
        $text = "Instalacion mezclada / Mixed install: PREPARE_AMD.ps1 $prepareScriptSet, $($mixed -join ', '). Reinstala esta version desde el launcher / Reinstall this version from the launcher."
        if (Get-Command Write-BogdyStartBlock -ErrorAction Ignore) { Write-BogdyStartBlock $text } else { Write-Host $text -ForegroundColor Red }
        exit 32
    }
}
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
foreach ($running in 'victory-amd','game_scarlett_master') {
    if (Get-Process $running -ErrorAction SilentlyContinue) { throw 'The game is running: prepare before starting it.' }
}
$home_ = Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'VIctoryBogdy'
# Without -CacheDirectory (the .cmd files), the folder chosen in the launcher.
if ([string]::IsNullOrWhiteSpace($CacheDirectory)) {
    $note = Join-Path $home_ 'launcher-cache-dir.txt'
    if (Test-Path -LiteralPath $note) {
        $chosen = (Get-Content -LiteralPath $note -Raw).Trim()
        if ($chosen -and (Split-Path $chosen -Leaf) -eq 'bogdy-cache' -and (Test-Path -LiteralPath (Split-Path $chosen -Parent))) { $CacheDirectory = $chosen }
    }
}
if ([string]::IsNullOrWhiteSpace($CacheDirectory)) { $CacheDirectory = Join-Path $home_ 'bogdy-cache' }
if ([string]::IsNullOrWhiteSpace($LogDirectory)) { $LogDirectory = Join-Path $home_ 'amd-preload-v1\logs' }
$list = Join-Path $CacheDirectory 'pipelines\created-pipelines.bin'
# V2.2: the engine scans the title's shaders itself, so no list is needed first.
$gameDir = $null
$launcherConfig = Join-Path $home_ 'launcher\config.json'
if (Test-Path -LiteralPath $launcherConfig -PathType Leaf) { try { $gameDir = (Get-Content -LiteralPath $launcherConfig -Raw | ConvertFrom-Json).game_dir } catch { $gameDir = $null } }
if ($env:VICTORY_GAME_DIR) { $gameDir = $env:VICTORY_GAME_DIR }
if ($GameDirectory) { $gameDir = $GameDirectory }
if (!$gameDir -or !(Test-Path -LiteralPath (Join-Path $gameDir 'game_scarlett_master.exe') -PathType Leaf)) {
    throw 'PREPARE requires a valid game folder / Selecciona la carpeta del juego en el launcher.'
}
New-Item -ItemType Directory -Force $LogDirectory | Out-Null

# The same engine environment as PLAY_AMD.ps1 (ENV_AMD.ps1): the switches that shape the pipelines are part of
# the warm manifest's identity, so the game's first start reuses what this makes. Give PREPARE the same
# VICTORY_LAUNCHER_SWITCHES and BOGDY_* as PLAY (START_PACKAGE.cmd does).
. (Join-Path $PSScriptRoot 'ENV_AMD.ps1')
if ($env:VICTORY_MIXED_SCRIPTS_OK -ne '1' -and -not (Get-Command Set-BogdyEngineEnvironment -ErrorAction Ignore)) {
    $text = 'Instalacion mezclada / Mixed install: ENV_AMD.ps1 lacks Set-BogdyEngineEnvironment. Reinstala esta version desde el launcher / Reinstall this version from the launcher.'
    if (Get-Command Write-BogdyStartBlock -ErrorAction Ignore) { Write-BogdyStartBlock $text } else { Write-Host $text -ForegroundColor Red }
    exit 32
}
$null = Set-BogdyEngineEnvironment -Root $root -Cache $CacheDirectory -Data $(if ([string]::IsNullOrWhiteSpace($DataDirectory)) { Join-Path $home_ 'data' } else { $DataDirectory }) -GameDirectory $gameDir -TextureRoomPercent $TextureRoomPercent -TextureProfile $TextureProfile
switch ($Experiment) {
    'wave64' { Remove-Item env:BOGDY_HOST_MAX_WAVE -ErrorAction SilentlyContinue }
    'threads-default' { Remove-Item env:BOGDY_PRELOAD_THREADS -ErrorAction SilentlyContinue }
}
$log = Join-Path $LogDirectory ((Get-Date -Format yyyyMMdd-HHmmss) + '-prepare.log')
Write-Host "Preparing shaders and pipelines into $CacheDirectory (log: $log)"
$process = Start-Process -FilePath $Executable -ArgumentList @('prepare') -WorkingDirectory $root -NoNewWindow -PassThru `
    -RedirectStandardOutput ($log + '.stdout.log') -RedirectStandardError $log
$null = $process.Handle
$process.WaitForExit()
Get-Content -LiteralPath ($log + '.stdout.log') -Tail 1
Write-Host "exit $($process.ExitCode)"
exit $process.ExitCode
