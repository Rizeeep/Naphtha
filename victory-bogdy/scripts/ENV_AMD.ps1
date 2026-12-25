# VIctory Bogdy V2.6: the engine environment that PLAY_AMD.ps1 and PREPARE_AMD.ps1 both set (dot-sourced by
# both). Every BOGDY_ variable outside the engine's RUNTIME_ONLY list (crates/bogdy-gpu/src/pipeline/manifest.rs)
# is part of the warm pipeline manifest's identity: when PREPARE and PLAY set different ones, the first start
# throws away what PREPARE made. So the switches that shape pipelines are set here, once, for both.
#
# - BOGDY_* the caller set (by hand or a test) that the engine reads (engine-switches.txt, generated from
#   crates/ by CHECK_SWITCHES.ps1 -Update) pass through; any other BOGDY_* is cleared.
# - The launcher's choices (VICTORY_LAUNCHER_SWITCHES="KEY=value;...") are applied, validated.
# - AMD-only values (32-lane waves, CPU set, VRAM saving) only when the card is AMD; NVIDIA and other cards
#   keep the engine's own defaults.
Set-StrictMode -Version Latest

# VICTORY-SCRIPT-SET: 2.8.0
# V2.8 (issue #208, mixed install): PLAY_AMD.ps1, PREPARE_AMD.ps1, ENV_AMD.ps1 and START_CHECKS_AMD.ps1 carry the
# line above with the same version, and each new one checks the others it uses before anything runs: a folder with
# scripts of two versions (a copy or an extraction over another version) stops with a clear message instead of failing
# later on a missing function. VICTORY_MIXED_SCRIPTS_OK=1 skips the check (tests only). Bump the four lines together.
$script:BogdyScriptSet = '2.8.0'
$script:BogdyMixedScriptsExitCode = 32
# The script-set line of `$Path`; '' when it has none (a script older than 2.8.0), 'missing' when there is no file.
function Get-BogdyScriptSetOf([string]$Path) {
    if (!(Test-Path -LiteralPath $Path -PathType Leaf)) { return 'missing' }
    foreach ($line in (Get-Content -LiteralPath $Path -TotalCount 80)) {
        if ($line -match '^# VICTORY-SCRIPT-SET: (\S+)\s*$') { return $Matches[1] }
    }
    return ''
}
# The scripts among `$Names` (beside this one) whose set is not this one's, as 'NAME (version)'.
function Get-BogdyMixedScripts([string]$Directory, [string[]]$Names) {
    foreach ($name in $Names) {
        $set = Get-BogdyScriptSetOf (Join-Path $Directory $name)
        if ($set -ne $script:BogdyScriptSet) { "$name ($(if ($set) { $set } else { 'older than 2.8.0' }))" }
    }
}
# The message of a mixed install, in the player's language where the start checks are loaded.
function Get-BogdyMixedScriptsText([string[]]$Mixed) {
    $es = "Instalacion mezclada: los scripts de esta carpeta no son de la misma version (esta es $($script:BogdyScriptSet); distintos: $($Mixed -join ', ')). Reinstala esta version desde el launcher (o descomprime de nuevo el ZIP completo en una carpeta vacia)."
    $en = "Mixed install: the scripts in this folder are not of the same version (this one is $($script:BogdyScriptSet); different: $($Mixed -join ', ')). Reinstall this version from the launcher (or extract the whole ZIP again into an empty folder)."
    if (Get-Command Get-BogdyText -ErrorAction Ignore) { Get-BogdyText $es $en } else { "$es`n$en" }
}
# Dot-sourced by a start script of another version (an older PLAY_AMD.ps1 or PREPARE_AMD.ps1 beside this file): stop
# here, before that script calls a function this file does not have or misses one it has.
if ($env:VICTORY_MIXED_SCRIPTS_OK -ne '1' -and $MyInvocation.PSCommandPath -and
    (Split-Path -Leaf $MyInvocation.PSCommandPath) -in 'PLAY_AMD.ps1', 'PREPARE_AMD.ps1') {
    $bogdyMixed = @(Get-BogdyMixedScripts (Split-Path -Parent $MyInvocation.PSCommandPath) (Split-Path -Leaf $MyInvocation.PSCommandPath))
    if ($bogdyMixed.Count) {
        $bogdyMixedText = Get-BogdyMixedScriptsText $bogdyMixed
        if (Get-Command Write-BogdyStartBlock -ErrorAction Ignore) { Write-BogdyStartBlock $bogdyMixedText } else { Write-Host $bogdyMixedText -ForegroundColor Red }
        # (`exit` in a dot-sourced file only leaves this file: the caller would go on.)
        [Environment]::Exit($script:BogdyMixedScriptsExitCode)
    }
}

# ---- V2.7 first install, AMD cards: THE ONE SWITCH for frame generation ------------------------------------------------
# What a first install's settings.ini gets as frame_generation on an AMD card whose template tier does not turn it off
# itself (Get-BogdyFirstInstallPlan: 10 GB and up). '2x' is what every release up to V2.6.0 seeded and is kept: changing
# it is the project owner's decision. 'off' is what AMD's own guidance asks for at this title's frame rates (60 fps before
# generation recommended, under 30 to be avoided; docs\environment-variables.md, "Primera instalacion segun VRAM").
# Values: off, 2x, 3x, 4x, default (the engine's own, off). Never touches a settings.ini that already exists, nor a card
# that is not AMD's.
$script:BogdyFirstInstallFrameGeneration = '2x'

# Set by the scripts themselves: a caller's value is not kept.
$script:BogdyOwnedSwitches = 'BOGDY_CACHE_DIR', 'BOGDY_DATA_DIR', 'BOGDY_GAME_DIR', 'BOGDY_FSR_PATH'

function Get-BogdyEngineSwitch {
    <#
    .SYNOPSIS
        The BOGDY_ variable names the engine reads (scripts\engine-switches.txt, one per line).
    #>
    [CmdletBinding()]
    [OutputType([string[]])]
    param([Parameter(Mandatory)][string]$ScriptsDirectory)
    $list = Join-Path $ScriptsDirectory 'engine-switches.txt'
    if (!(Test-Path -LiteralPath $list -PathType Leaf)) { return [string[]]@() }
    [string[]](Get-Content -LiteralPath $list | Where-Object { $_ -match '^BOGDY_[A-Z0-9_]+$' })
}

function Get-BogdyGpuVendor {
    <#
    .SYNOPSIS
        AMD, NVIDIA, INTEL or OTHER, as the engine decides it: AMD whenever an AMD display adapter is present
        (V2.8: the engine runs on the AMD card of a hybrid laptop, a Ryzen's own graphics beside another maker's
        card too, whatever was asked), else the maker of the other adapters, else OTHER. The launcher's choice
        (GPU_VENDOR) or BOGDY_GPU_VENDOR only counts when no adapter can be read.
    #>
    [CmdletBinding()]
    [OutputType([string])]
    param([string]$Requested, [object[]]$Cards)
    # V2.6: the request (the launcher sends AMD to every PC without a GeForce, Intel ones too) is confirmed by the adapters
    # present. -Cards (objects with Name and PNPDeviceID) is for the simulation test; without it the display adapters are read.
    $cards = @()
    $listed = $true
    if ($PSBoundParameters.ContainsKey('Cards')) { $cards = @($Cards) }
    else { try { $cards = @(Get-CimInstance -ClassName Win32_VideoController -ErrorAction Stop) } catch { $cards = @(); $listed = $false } }
    # The software adapters (Microsoft Basic Render / Display, a VM's) are no card.
    $cards = @($cards | Where-Object { "$($_.PNPDeviceID)" -notmatch 'VEN_1414' -and "$($_.Name)" -notmatch 'Basic (Render|Display)|Remote Display|Hyper-V|Virtual Display' })
    # No adapter to go by (could not be read, or only software ones: a VM, Basic Render): the request is all there is (as in V2.5).
    if (-not $cards.Count -and $Requested -match '^(AMD|NVIDIA)$') { return $Requested.ToUpperInvariant() }
    $amd = @($cards | Where-Object { "$($_.PNPDeviceID)" -match 'VEN_1002' })
    $nvidia = @($cards | Where-Object { "$($_.PNPDeviceID)" -match 'VEN_10DE' })
    $intel = @($cards | Where-Object { "$($_.PNPDeviceID)" -match 'VEN_8086' })
    # V2.8: the engine's rule (crates\bogdy-gpu\src\vendor.rs amd_verdict, the launcher's amd_adapter): one AMD adapter
    # anywhere is the card the game runs on. A hybrid laptop's Ryzen graphics ("AMD Radeon(TM) Graphics", "780M") beside a
    # GeForce or an Intel Arc is AMD: the AMD values apply and the other card's request is dropped.
    if ($amd.Count) { return 'AMD' }
    if ($nvidia.Count) { return 'NVIDIA' }
    # Intel graphics (Arc, Iris Xe, UHD): no AMD block, no hardware ray tracing forced.
    if ($intel.Count) { return 'INTEL' }
    'OTHER'
}

function Get-BogdyCardMemoryBytes {
    <#
    .SYNOPSIS
        The largest display adapter's own memory in bytes, from the registry; 0: unknown.
    #>
    [CmdletBinding()]
    [OutputType([long])]
    param()
    $bytes = 0L
    foreach ($key in (Get-ChildItem -LiteralPath 'HKLM:\SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}' -ErrorAction SilentlyContinue)) {
        try {
            $value = Get-ItemPropertyValue -LiteralPath $key.PSPath -Name 'HardwareInformation.qwMemorySize' -ErrorAction Stop
            if ($value -is [byte[]]) { $value = [BitConverter]::ToInt64($value, 0) }
            $bytes = [Math]::Max($bytes, [int64]$value)
        } catch { continue }
    }
    $bytes
}

function Get-BogdyVramPlan {
    <#
    .SYNOPSIS
        The memory-related values ENV_AMD sets for an AMD card, by its own memory and the RAM (no picture setting
        is touched: textures, mips shown, LOD, ray tracing and the output size stay as they are).
    .DESCRIPTION
        KeptMipsMB: the kept-mip cap in MB; $null leaves it to the engine (target/24, 128-512 MB).
        Preload: the pipeline-preload variables to set (a value the caller set still wins).
        - VRAM unknown (0): the values of V2.4 (nothing to decide on).
        - VRAM 15 GiB or more: the values of V2.4, unchanged (2048 MB; RAM 16 GB: drawn+no-depth; RAM 32 GB: +quad).
        - VRAM 8 GiB or less: no kept-mip cap (engine's own), no quad, no drawn/no-depth retention.
        - Between (above 8.5 GiB and under 15 GiB): exactly the values of V2.4 (cap 1024 MB; RAM 16 GB: drawn+no-depth;
          RAM 32 GB: +quad).
        QuadLean (V2.6 opt-in, VICTORY_QUAD_LEAN=1, PR #55): quad only on a card of 20 GiB or more (or unknown). Every
        quad variant kept made adds to the driver's own card memory: on an RX 7800 XT (16 GB, RAM 64 GB) about 112,800
        pipelines took 4.0-4.2 GB of it and the card stayed at its budget the whole session; without quad about 82,700
        took 2.3-2.5 GB (the PR author's figures, one PC). Off by default: the V2.5.0 defaults stay as they were.
    #>
    [CmdletBinding()]
    [OutputType([hashtable])]
    param([long]$VramBytes, [double]$RamGb, [switch]$QuadLean)
    $preload = [ordered]@{}
    $small = $VramBytes -gt 0 -and $VramBytes -le (8GB + 512MB)
    $keptMips = $null
    if (-not $small) { $keptMips = $(if ($VramBytes -ge 15GB) { '2048' } else { '1024' }) }
    if (-not $small -and $RamGb -ge 16) { $preload['BOGDY_KEEP_DRAWN_PIPELINES'] = '1'; $preload['BOGDY_PRELOAD_NO_DEPTH'] = 'all' }
    # With QuadLean: quad variants only where the card has room for them, 20 GiB or more, or unknown (V2.4's values).
    $roomForQuad = -not $QuadLean -or $VramBytes -le 0 -or $VramBytes -ge 20GB
    if (-not $small -and $RamGb -ge 32 -and $roomForQuad) { $preload['BOGDY_KEEP_QUAD'] = 'all' }
    @{ KeptMipsMB = $keptMips; Preload = $preload; Small = $small }
}

function Get-BogdyRamBytes {
    <#
    .SYNOPSIS
        The installed RAM in bytes; 0: unknown. CIM first. Where CIM itself cannot load (its type initializer
        throws, which -ErrorAction does not stop: issue #22), .NET's own figure of the physical memory.
    #>
    [CmdletBinding()]
    [OutputType([long])]
    param()
    try {
        $bytes = [long](Get-CimInstance -ClassName Win32_ComputerSystem -ErrorAction Stop).TotalPhysicalMemory
        if ($bytes -gt 0) { return $bytes }
    } catch { }
    try { [long][GC]::GetGCMemoryInfo().TotalAvailableMemoryBytes } catch { 0L }
}

# The settings.ini files this start could not read: looked at once, so that it neither waits again nor sees two states.
$script:BogdyUnreadSettings = @{}

function Read-BogdySettingText {
    <#
    .SYNOPSIS
        The text of a settings.ini ('' when it is empty), or $null when it cannot be read: held by another program for more
        than 2 s, or not allowed. Never throws: said once, and the start goes on as if the file had no rows.
    #>
    [CmdletBinding()]
    [OutputType([string])]
    param([Parameter(Mandatory)][string]$Path)
    if ($script:BogdyUnreadSettings.ContainsKey($Path)) { return $null }
    for ($try = 1; ; $try++) {
        try { return "$(Get-Content -LiteralPath $Path -Raw -Encoding UTF8 -ErrorAction Stop)" }
        catch {
            if ($try -lt 20) { Start-Sleep -Milliseconds 100; continue }
            $script:BogdyUnreadSettings[$Path] = $true
            Write-Host "settings.ini could not be read ($_); the start goes on without the scripts looking at it. Close the program that holds it."
            return $null
        }
    }
}

function Update-BogdyTestedSetting {
    <#
    .SYNOPSIS
        V2.3: once, gives a settings.ini from an earlier release the tested anisotropy and texture distance
        where it still says 'default'. A value the player chose stays; after this one time, 'default' stays too.
    .PARAMETER TitleData
        The folder of settings.ini.
    .PARAMETER CardMB
        The card's memory in MB (0: unknown). The texture distance is raised from 12 GB on only: it asks
        for more texture memory.
    #>
    [CmdletBinding()]
    [OutputType([void])]
    param([Parameter(Mandatory)][string]$TitleData, [long]$CardMB)
    $ini = Join-Path $TitleData 'settings.ini'
    $marker = Join-Path $TitleData 'victory-tested-settings-v23'
    if ("$env:VICTORY_KEEP_SETTINGS" -match '^\s*1\s*$' -or (Test-Path -LiteralPath $marker) -or
        !(Test-Path -LiteralPath $ini -PathType Leaf)) { return }
    $text = Read-BogdySettingText -Path $ini
    if ([string]::IsNullOrEmpty($text)) { return }
    $tested = [ordered]@{ anisotropy = '16x' }
    if ($CardMB -ge 11264) { $tested['tex_lod_scale_global'] = '1.5' }
    $changed = [System.Collections.Generic.List[string]]::new()
    $seen = 0
    foreach ($key in $tested.Keys) {
        if ($text -match "(?m)^[ \t]*$key[ \t]*=") { $seen++ }
        $pattern = "(?m)^([ \t]*$key[ \t]*=[ \t]*)default(?=[ \t]*\r?$)"
        if ($text -match $pattern) {
            $text = $text -replace $pattern, "`${1}$($tested[$key])"
            $changed.Add("$key = $($tested[$key])")
        }
    }
    if ($changed.Count) {
        # A file that cannot be written must not stop the start: no marker, so it is tried again next time.
        try { Set-BogdySettingFile -Path $ini -Backup "$ini.bak-v23" -Text $text }
        catch {
            Write-Host "settings.ini: the tested settings could not be filled in ($_); the start goes on with the file as it is."
            return
        }
        Write-Host "Tested settings filled in where 'default' was: $($changed -join ', ') (before: settings.ini.bak-v23; F10 changes them)"
    }
    # A file that lacks a key yet (the engine adds it) is looked at again next time.
    if ($seen -eq $tested.Count) { New-Item -ItemType File -Path $marker -Force -ErrorAction SilentlyContinue | Out-Null }
}

function Get-BogdySettingsRow {
    <#
    .SYNOPSIS
        The rows of a settings.ini's text as the engine reads them (settings\file.rs entry): key -> its section and value,
        without an inline comment; the last line of a key counts, a line with no value does not.
    #>
    [CmdletBinding()]
    [OutputType([System.Collections.Specialized.OrderedDictionary])]
    param([AllowEmptyString()][string]$Text)
    # Ordinal: to the engine 'Resolution' is not the row 'resolution'.
    $rows = [System.Collections.Specialized.OrderedDictionary]::new([StringComparer]::Ordinal)
    $section = ''
    foreach ($raw in "$Text".Split("`n")) {
        $line = $raw.Trim()
        if ($line -match '^\[.*\]$') { $section = $line; continue }
        if ($line -match '^[;#\[]' -or -not $line.Contains('=')) { continue }
        $key, $value = $line.Split('=', 2)
        $key = $key.Trim(); $value = ($value -split '[;#]', 2)[0].Trim()
        if ($key -cmatch '^[A-Za-z0-9_]+$' -and $value) { $rows[$key] = @{ Section = $section; Value = $value } }
    }
    # (The comma: a dictionary with no rows is returned as it is.)
    , $rows
}

function Test-BogdyPartialSetting {
    <#
    .SYNOPSIS
        V3.1 Deluxe: whether a settings.ini is only a few rows (launcher 2.2 on saves its old choices, always the PS5 preset
        row at least, before PREPARE or PLAY run), so that this release's tested settings and the card's memory tier were
        never written. V3.0 and V3.1.0 left such a file as it was: one played with for days matches too.
    .DESCRIPTION
        True only without the marker of the tested settings (victory-tested-settings-v23: that was done here already),
        with one of resolution, anisotropy and tex_lod_scale_global missing, and with fewer than half of the template's
        rows. A file the scripts or the engine made has them all, one of an old release nearly all: those are left alone.
        VICTORY_KEEP_SETTINGS=1: never.
    #>
    [CmdletBinding()]
    [OutputType([bool])]
    param([Parameter(Mandatory)][string]$TitleData, [Parameter(Mandatory)][string]$Template)
    $ini = Join-Path $TitleData 'settings.ini'
    if ("$env:VICTORY_KEEP_SETTINGS" -match '^\s*1\s*$' -or !(Test-Path -LiteralPath $ini -PathType Leaf) -or
        (Test-Path -LiteralPath (Join-Path $TitleData 'victory-tested-settings-v23'))) { return $false }
    $text = Read-BogdySettingText -Path $ini
    if ($null -eq $text) { return $false }
    $rows = Get-BogdySettingsRow $text
    $missing = @('resolution', 'anisotropy', 'tex_lod_scale_global' | Where-Object { -not $rows.Contains($_) })
    if (-not $missing.Count) { return $false }
    $all = Get-BogdySettingsRow $Template
    $known = @($rows.Keys | Where-Object { $all.Contains($_) })
    2 * $known.Count -lt $all.Count
}

function Test-BogdyPlayed {
    <#
    .SYNOPSIS
        3.1.1 Deluxe: whether the game ran with this data folder before: the engine writes effective.json at every start and
        the title keeps its saves there. A launcher that only saved its choices leaves neither.
    #>
    [CmdletBinding()]
    [OutputType([bool])]
    param([Parameter(Mandatory)][string]$TitleData)
    (Test-Path -LiteralPath (Join-Path $TitleData 'effective.json')) -or (Test-Path -LiteralPath (Join-Path $TitleData 'saves'))
}

function Merge-BogdySetting {
    <#
    .SYNOPSIS
        The template's text with every row of the player's own file laid over it, one that says 'default' too; a row the
        template does not have goes at the end, under its section.
    #>
    [CmdletBinding()]
    [OutputType([string])]
    param([Parameter(Mandatory)][string]$Template, [AllowEmptyString()][string]$Own)
    $rows = Get-BogdySettingsRow $Own
    $newline = if ($Template.Contains("`r`n")) { "`r`n" } else { "`n" }
    $used = [System.Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    $lines = foreach ($raw in $Template.Split("`n")) {
        $end = if ($raw.EndsWith("`r")) { "`r" } else { '' }
        if ($raw -cmatch '^([a-z][a-z0-9_]*) = ' -and $rows.Contains($Matches[1])) {
            $null = $used.Add($Matches[1])
            "$($Matches[1]) = $($rows[$Matches[1]].Value)$end"
        }
        else { $raw }
    }
    $text = $lines -join "`n"
    $section = $null
    foreach ($key in $rows.Keys) {
        if ($used.Contains($key)) { continue }
        if (-not $text.EndsWith("`n")) { $text += $newline }
        if ($rows[$key].Section -cne $section) {
            $section = $rows[$key].Section
            if ($section) { $text += "$newline$section$newline" }
        }
        $text += "$key = $($rows[$key].Value)$newline"
    }
    $text
}

function Set-BogdySettingFile {
    <#
    .SYNOPSIS
        Replaces a settings.ini that is there: the text goes to a file beside it, the old one is copied to -Backup, and the
        new one takes its place in one step, so a write that fails never leaves it empty or cut. Throws when it cannot.
    #>
    [CmdletBinding()]
    [OutputType([void])]
    param([Parameter(Mandatory)][string]$Path, [Parameter(Mandatory)][string]$Backup, [Parameter(Mandatory)][string]$Text)
    if ((Get-Item -LiteralPath $Path -Force -ErrorAction Stop).IsReadOnly) { throw "$Path is read-only" }
    $new = "$Path.new"
    try {
        Set-Content -LiteralPath $new -Value $Text -NoNewline -Encoding utf8NoBOM -ErrorAction Stop
        # A virus scanner or an indexer may hold a file just written for a moment: tried for up to 2 s.
        for ($try = 1; ; $try++) {
            try {
                Copy-Item -LiteralPath $Path -Destination $Backup -Force -ErrorAction Stop
                [IO.File]::Move($new, $Path, $true)
                break
            } catch { if ($try -ge 20) { throw }; Start-Sleep -Milliseconds 100 }
        }
    }
    finally { if (Test-Path -LiteralPath $new) { Remove-Item -LiteralPath $new -Force -ErrorAction SilentlyContinue } }
}

function Update-BogdyHudlessSetting {
    <#
    .SYNOPSIS
        V3.1 Deluxe, once, on an RX 9000: the line 'fsr_hudless = off' that the settings template of V2.2 to V3.1.0 wrote
        by itself becomes 'default'. The F10 menu writes the same line, so an 'off' the player chose before is changed too.
    .DESCRIPTION
        Since V3.0 the file wins over the start script's BOGDY_FSR_HUDLESS=1, so that line left the
        HUD in the picture AMD's frame generation works on. Only on the cards where the script sets that variable. The
        marker is written the first time whatever the file says: an 'off' put there afterwards stays.
    #>
    [CmdletBinding()]
    [OutputType([void])]
    param([Parameter(Mandatory)][string]$TitleData)
    $ini = Join-Path $TitleData 'settings.ini'
    $marker = Join-Path $TitleData 'victory-fsr-hudless-v31'
    if ("$env:VICTORY_KEEP_SETTINGS" -match '^\s*1\s*$' -or (Test-Path -LiteralPath $marker) -or
        !(Test-Path -LiteralPath $ini -PathType Leaf)) { return }
    try {
        $text = Read-BogdySettingText -Path $ini
        if ($null -eq $text) { return }
        $pattern = '(?m)^fsr_hudless = off(?=[ \t]*\r?$)'
        if ("$text" -cmatch $pattern) {
            Set-BogdySettingFile -Path $ini -Backup "$ini.bak-hudless" -Text ($text -creplace $pattern, 'fsr_hudless = default')
            Write-Host "RX 9000: 'fsr_hudless = off' in settings.ini is now 'default', once, which keeps the HUD out of FSR frame generation. Earlier versions wrote that line by themselves; if you had chosen 'off', set it again and it stays (before: settings.ini.bak-hudless)."
        }
        New-Item -ItemType File -Path $marker -Force | Out-Null
    } catch { Write-Host "settings.ini: fsr_hudless could not be brought up to date ($_); the start goes on with the file as it is." }
}

function Get-BogdyPictureMode {
    <#
    .SYNOPSIS
        The console and output size of a picture mode (BOGDY-PICTURE-MODES: VICTORY_PICTURE_MODE, the
        launcher's choice, or settings.ini's picture_mode), as the engine's PICTURE_MODES; $null for
        'default' (custom) or an unknown name. Resolution $null: the title's own.
    #>
    [CmdletBinding()]
    [OutputType([hashtable])]
    param([string]$Name)
    switch -Regex ("$Name".Trim()) {
        '^(series-s-fsr|series-s)$' { return @{ Console = 'series-s'; Resolution = $null } }
        '^(1080p-to-1440p|1080p-fsr|native-1440p)$' { return @{ Console = 'series-x'; Resolution = '2560x1440' } }
        '^series-x$' { return @{ Console = 'series-x'; Resolution = $null } }
    }
    $null
}

function Get-BogdySavedSetting {
    <#
    .SYNOPSIS
        A value of the F10 menu's settings.ini (the newest under BOGDY_DATA_DIR); $null when it has none.
    #>
    [CmdletBinding()]
    [OutputType([string])]
    param([Parameter(Mandatory)][string]$Data, [Parameter(Mandatory)][string]$Key)
    $ini = Get-ChildItem -LiteralPath $Data -Directory -ErrorAction SilentlyContinue |
        ForEach-Object { Join-Path $_.FullName 'settings.ini' } | Where-Object { Test-Path -LiteralPath $_ -PathType Leaf } |
        Sort-Object { (Get-Item -LiteralPath $_ -Force).LastWriteTime } -Descending | Select-Object -First 1
    if (-not $ini) { return }
    $pattern = "^\s*$([regex]::Escape($Key))\s*=\s*([^;#\s]+)"
    $value = $null
    foreach ($line in "$(Read-BogdySettingText -Path $ini)" -split '\r\n|\n|\r') { if ($line -match $pattern) { $value = $Matches[1] } }
    if ($value) { $value }
}

function Test-BogdyLegacyLauncher {
    <#
    .SYNOPSIS
        Audit A #2: whether this start comes from a launcher older than 2.2.0 (the published 2.0.0/2.1.0), which writes no
        settings.ini and sends its choices by the environment only.
    .DESCRIPTION
        A launcher start sends VICTORY_LAUNCHER_SWITCHES (or VICTORY_F10_START); launcher 2.2.0 on (the V3.0 one) also sends
        VICTORY_LAUNCHER_VERSION. No launcher variable at all: a start by hand, not a launcher's.
    #>
    [CmdletBinding()]
    [OutputType([bool])]
    param([string]$Switches, [string]$F10Start, [string]$Version)
    if ([string]::IsNullOrWhiteSpace($Switches) -and [string]::IsNullOrWhiteSpace($F10Start)) { return $false }
    # Only the V3.0 launcher (2.2.0 on) sends VICTORY_LAUNCHER_VERSION; the published 2.0.0/2.1.0 never do.
    if (-not [string]::IsNullOrWhiteSpace($Version)) { return $false }
    $true
}

function Get-BogdyLegacyLauncherForce {
    <#
    .SYNOPSIS
        Audit A #2: an older launcher's choices as the settings rows they mean, KEY -> value, for VICTORY_FORCE_<KEY>.
    .DESCRIPTION
        V3.0 takes a game setting from settings.ini only, unless VICTORY_FORCE_<KEY> forces it for the session, so
        a 2.x launcher's RT off, PS5 on/off, render scale, frame generation, HDR, size and picture mode were lost
        whenever the file said otherwise. Its game menu options (VICTORY_F10_START "key=value;...", "!key" too) are
        taken as they are; then its Play page: RT=off forces ray_tracing off; RT=hardware raises a file's 'off' to
        RaiseTo (the card's tier preset) as 2.x did; PRESET_PS5 1/on or 0/off forces the PS5 preset; scale, frame
        generation, generator, HDR, size and picture mode only where the game menu options did not set the row.
        Values are checked here and again by the engine (an unknown value is said and not forced).
    #>
    [CmdletBinding()]
    [OutputType([System.Collections.Specialized.OrderedDictionary])]
    param([string]$Switches, [string]$F10Start, [string]$PresetPs5, [string]$PictureMode, [string]$SavedRayTracing, [string]$RaiseTo)
    $force = [ordered]@{}
    foreach ($pair in "$F10Start".Split(';')) {
        $k, $v = $pair.Split('=', 2)
        if ($null -eq $v) { continue }
        $k = $k.Trim(); if ($k.StartsWith('!')) { $k = $k.Substring(1) }; $k = $k.ToLowerInvariant(); $v = $v.Trim()
        if ($k -cmatch '^[a-z][a-z0-9_]{0,39}$' -and $v -cmatch '^[A-Za-z0-9 ._%-]{1,24}$') { $force[$k.ToUpperInvariant()] = $v }
    }
    $scales = @{ '1' = 'native'; '1.0' = 'native'; '0.77' = 'ultra quality'; '0.72' = 'high quality'; '0.667' = 'quality'; '0.67' = 'quality'; '0.58' = 'balanced'; '0.5' = 'performance'; '0.333' = 'ultra performance'; '0.33' = 'ultra performance' }
    $absent = { param($key, $value) if ($null -ne $value -and -not $force.Contains($key)) { $force[$key] = $value } }
    foreach ($kv in "$Switches".Split(';')) {
        $k, $v = $kv.Split('=', 2)
        if ($null -eq $v) { continue }
        $v = $v.Trim()
        switch -CaseSensitive ($k.Trim()) {
            'RT' {
                if ($v -ceq 'off') { $force['RAY_TRACING'] = 'off' }
                elseif ($v -ceq 'hardware' -and "$SavedRayTracing" -eq 'off' -and $RaiseTo -cmatch '^(lite|full)$') { & $absent 'RAY_TRACING' $RaiseTo }
            }
            'UPSCALER_SCALE' { & $absent 'UPSCALER_MODE' $scales[$v] }
            'FRAME_GENERATION' { if ($v -cmatch '^(off|2x)$') { & $absent 'FRAME_GENERATION' $v } }
            'FRAME_GENERATOR' { if ($v -cmatch '^(fsr|xess)$') { & $absent 'FRAME_GENERATOR' $v } }
            'HDR' { & $absent 'HDR' $(switch ($v) { '0' { 'off' } '1' { 'on' } default { $null } }) }
            'RESOLUTION' { if ($v -cmatch '^\d{3,4}x\d{3,4}$') { & $absent 'RESOLUTION' $v } }
        }
    }
    # (Spelled in two: VICTORY_FORCE_<KEY> of the PS5 row is no switch name for CHECK_SWITCHES.)
    $ps5Key = ('BOGDY', 'PRESET') -join '_'
    if ("$PresetPs5".Trim() -cmatch '^(1|on)$') { $force[$ps5Key] = 'ps5' }
    elseif ("$PresetPs5".Trim() -cmatch '^(0|off)$') { $force[$ps5Key] = 'off' }
    $mode = "$PictureMode".Trim().ToLowerInvariant()
    if ($mode -cmatch '^(series-s-fsr|series-s|1080p-to-1440p|1080p-fsr|native-1440p|series-x)$') { & $absent 'PICTURE_MODE' $mode }
    $force
}

function Set-BogdyOutputSize {
    <#
    .SYNOPSIS
        This start's output size and ultrawide, every card, for PREPARE and PLAY alike.
    .DESCRIPTION
        BOGDY_RESOLUTION, first of: the caller's; a size picked by hand in the F10 menu while the launcher's
        picture mode was the current one; the picture mode's; the settings file's. VICTORY_RESOLUTION_SOURCE
        says 'picked' (the player's own) or 'default' (the template's or the picture mode's). The engine reads
        the size only from BOGDY_RESOLUTION, and it is part of the pipeline manifest identity.
        BOGDY_ULTRAWIDE (the launcher's On / Off, or the caller's) wins over VICTORY_ULTRAWIDE, the F10 value.
        VICTORY_FORCE_RESOLUTION and VICTORY_FORCE_ULTRAWIDE (one session) win over all of it, and
        VICTORY_FORCE_PICTURE_MODE over VICTORY_PICTURE_MODE: the engine shows the forced value in its row, but takes
        size and ultrawide from the variables set here alone.
    #>
    [CmdletBinding()]
    param([Parameter(Mandatory)][string]$Data)
    if ("$env:VICTORY_FORCE_ULTRAWIDE".Trim() -match '^(auto|on|off)$') { $env:BOGDY_ULTRAWIDE = "$env:VICTORY_FORCE_ULTRAWIDE".Trim().ToLowerInvariant() }
    if ("$env:VICTORY_FORCE_RESOLUTION".Trim() -match '^\d{3,4}x\d{3,4}$') {
        $env:BOGDY_RESOLUTION = "$env:VICTORY_FORCE_RESOLUTION".Trim().ToLowerInvariant()
        $env:VICTORY_RESOLUTION_SOURCE = 'picked'
        Write-Host "Output size $env:BOGDY_RESOLUTION (VICTORY_FORCE_RESOLUTION, this start only)."
    }
    if ([string]::IsNullOrWhiteSpace($env:BOGDY_ULTRAWIDE)) {
        $ultrawide = Get-BogdySavedSetting -Data $Data -Key 'ultrawide'
        $env:VICTORY_ULTRAWIDE = if ($ultrawide -match '^(on|off)$') { $ultrawide.ToLowerInvariant() } else { 'auto' }
    }
    if (-not [string]::IsNullOrWhiteSpace($env:BOGDY_RESOLUTION)) { return }
    $modeName = if (Get-BogdyPictureMode -Name $env:VICTORY_FORCE_PICTURE_MODE) { $env:VICTORY_FORCE_PICTURE_MODE } else { $env:VICTORY_PICTURE_MODE }
    $mode = Get-BogdyPictureMode -Name $modeName
    $saved = Get-BogdySavedSetting -Data $Data -Key 'resolution'
    if ($saved -notmatch '^\d{3,4}x\d{3,4}$') { $saved = $null }
    $note = Get-BogdySavedSetting -Data $Data -Key 'resolution_picked'
    $picked = $false
    if ($saved -and $note) {
        $current = if ($mode) { "$modeName".Trim() } else { 'f10' }
        $picked = $note -eq $current
    }
    elseif ($saved -and -not ($mode -and $mode.Resolution)) {
        # No note (a file from V2.3 or earlier): a size the scripts never write was picked by hand.
        $picked = $saved -ne '2560x1440'
        if ($saved -eq '1920x1080') {
            $height = 0
            try { $height = [int](Get-CimInstance Win32_VideoController -ErrorAction Stop | Measure-Object CurrentVerticalResolution -Maximum).Maximum } catch {}
            $picked = $height -gt 1080
        }
    }
    $size = if ($picked) { $saved } elseif ($mode) { $mode.Resolution } else { $saved }
    if (-not $size) { return }
    $env:BOGDY_RESOLUTION = $size
    $env:VICTORY_RESOLUTION_SOURCE = if ($picked) { 'picked' } else { 'default' }
    Write-Host "Output size $size ($(if ($picked) { 'picked in the F10 menu' } elseif ($mode) { 'picture mode' } else { 'settings file' }))."
}

function Test-BogdyOlderRadeon {
    <#
    .SYNOPSIS
        A Radeon older than RDNA 2 (RX 400/500/5000, Vega, R7/R9, HD), by its name. Unknown names: no.
    #>
    [CmdletBinding()]
    [OutputType([bool])]
    param([string]$Name)
    if ($Name -match 'RX\s*(6|7|9)\d{3}') { return $false }
    [bool]($Name -match 'RX\s*(5\d{3}|[45]\d{2})(?!\d)|RX Vega|Radeon\s*(\(TM\))?\s*(Pro\s+)?(RX\s+)?(VII|Vega)|R[79] \d{3}|Radeon HD')
}

function Get-BogdyCardClass {
    <#
    .SYNOPSIS
        V2.7: what the scripts can tell of an AMD adapter beyond its name: older than RDNA 2 (Test-BogdyOlderRadeon, by
        name, unchanged) and integrated graphics (shared memory, UMA), by name or by the size of its own memory.
    .DESCRIPTION
        Integrated, by name: an AMD adapter named as a processor's graphics ("Radeon(TM) Graphics", "Radeon 780M",
        "Vega 8 Graphics") with no Radeon card of its own beside it. Integrated, by memory, for a name that says
        neither: own (dedicated) memory known and under 3.5 GiB, which is what the BIOS sets aside for an integrated
        one (512 MB to 4 GB); a name that says "card" (RX, Pro) is believed over the size (2 GB cards exist).
        The scripts read no shared-memory figure they can trust (Windows gives every adapter half the RAM as shared,
        a card of its own too) and not the D3D12 UMA flag: that is the engine's to pass on (see
        docs\environment-variables.md). So this is a hint for the first install's template and for the console, and
        the ray-tracing-off decision stays on the name alone, as tested.
    .PARAMETER Names
        The display adapters' names.
    .PARAMETER DedicatedBytes
        Get-BogdyCardMemoryBytes (0: unknown).
    .OUTPUTS
        Older, Integrated (booleans) and Evidence (text for the console; empty when neither).
    #>
    [CmdletBinding()]
    [OutputType([hashtable])]
    param([string[]]$Names, [long]$DedicatedBytes)
    $all = @($Names | Where-Object { $_ })
    $older = Test-BogdyOlderRadeon ($all -join ' ')
    # Names as the drivers give them: "Radeon (TM) RX 480 Graphics" (a card), "Radeon(TM) 8060S Graphics", "Radeon 780M".
    $ownCard = @($all | Where-Object { $_ -match 'Radeon\s*(\(TM\))?\s+(RX|Pro|VII)' -and $_ -notmatch 'Vega \d+ Graphics' })
    $processorGraphics = @($all | Where-Object { $_ -match 'Radeon\s*(\(TM\))?\s+(\d{3,4}[MS]\b|Graphics\b)|Vega \d+ Graphics' })
    $byName = $processorGraphics.Count -gt 0 -and $ownCard.Count -eq 0
    # A name that says "a card of its own" (RX, Pro) is believed over the size: 2 GB cards exist (RX 550, RX 6300).
    $byMemory = $ownCard.Count -eq 0 -and $DedicatedBytes -gt 0 -and $DedicatedBytes -lt (3GB + 512MB)
    $evidence = [System.Collections.Generic.List[string]]::new()
    if ($older) { $evidence.Add('older than RDNA 2 by its name') }
    if ($byName) { $evidence.Add("a processor's graphics by its name") }
    if ($byMemory) { $evidence.Add("own memory $([Math]::Round($DedicatedBytes / 1GB, 1)) GiB, the size of a BIOS reserve (shared memory, UMA)") }
    @{ Older = $older; Integrated = ($byName -or $byMemory); Evidence = ($evidence -join '; ') }
}

function Get-BogdyFirstInstallPlan {
    <#
    .SYNOPSIS
        V2.7: the values a FIRST install's settings.ini gets on an AMD card, by the card's own memory (not by its name).
        A settings.ini that exists is never touched by this.
    .DESCRIPTION
        Only values the engine already has (F10 shows and changes each). Tiers, by the registry's dedicated memory:
          15 GiB or more ('16 GB'), and unknown (0): the template as shipped up to V2.6.0 (ray_tracing full,
              tex_lod_scale_global 1.5). The one tier played and measured (RX 9060 XT 16 GB).
          11 GiB to under 15 ('12 GB'): the same (the update of an older install raises the texture distance from
              11 GiB on too: Update-BogdyTestedSetting).
          over 8.5 to under 11 GiB ('10 GB'): texture distance left to the title (default), as that update does.
          over 6.5 to 8.5 GiB ('8 GB'): + ray_tracing lite, frame generation off.
          over 4.5 to 6.5 GiB ('6 GB'): + ray_tracing off (the title's lowest preset; the hardware path stays on).
          4.5 GiB or less ('4 GB or less'), and integrated graphics whatever its reserve: + textures 1 level down.
        Every tier under 16 GB is a HYPOTHESIS: no card of that size was played by this project. Each picks what asks
        for less card memory, not what gives more frames.
        3.1.1 Deluxe: over 8.5 GiB, RDNA 2 and newer, a first install starts as the project's owner plays it (2026-12-23):
        ultra quality, the title's own shadows and motion blur, ray tracing full; reflections medium, as V3.1.0's. The highest set of the
        template (image_preset highest, crates\bogdy-game\src\highest.rs) is a choice in F10 and in the launcher.
          8.5 GiB or less, integrated graphics, a Radeon older than RDNA 2 and an unknown size: V3.1.0's values
              (downtown the engine and the driver cannot do without 7.7 GB on a 16 GB card).
    .PARAMETER FrameGeneration
        The tiers of 10 GB and up take it as it is ($script:BogdyFirstInstallFrameGeneration).
    .PARAMETER Older
        A Radeon before RDNA 2 (Test-BogdyOlderRadeon).
    .OUTPUTS
        Tier (name), Validated (played on hardware of that size), Reduced (asks for less card memory than the template
        as shipped), Settings (ordered: key -> value, each a line of default-settings.ini).
    #>
    [CmdletBinding()]
    [OutputType([hashtable])]
    param(
        [long]$VramBytes,
        [switch]$Integrated,
        [switch]$Older,
        [ValidateSet('off', '2x', '3x', '4x', 'default')][string]$FrameGeneration = $script:BogdyFirstInstallFrameGeneration
    )
    $settings = [ordered]@{ ray_tracing = 'full'; tex_lod_scale_global = '1.5'; texture_detail = 'default'; frame_generation = $FrameGeneration
        image_preset = 'default'; upscaler_mode = 'ultra quality'; directional_shadow_quality = 'default'; local_shadow_quality = 'default'
        reflection_quality = 'medium'; motion_blur = 'default' }   # as the project's owner plays it (2026-12-23); 'highest' is a choice in F10
    $validated = $false
    if ($Integrated -or ($VramBytes -gt 0 -and $VramBytes -le (4GB + 512MB))) {
        $tier = if ($Integrated) { 'integrated graphics' } else { '4 GB or less' }
        $settings.ray_tracing = 'off'; $settings.tex_lod_scale_global = 'default'; $settings.texture_detail = '1 level down'; $settings.frame_generation = 'off'
    }
    elseif ($VramBytes -le 0) { $tier = 'unknown'; $validated = $true }
    elseif ($VramBytes -le (6GB + 512MB)) { $tier = '6 GB'; $settings.ray_tracing = 'off'; $settings.tex_lod_scale_global = 'default'; $settings.frame_generation = 'off' }
    elseif ($VramBytes -le (8GB + 512MB)) { $tier = '8 GB'; $settings.ray_tracing = 'lite'; $settings.tex_lod_scale_global = 'default'; $settings.frame_generation = 'off' }
    elseif ($VramBytes -lt 11GB) { $tier = '10 GB'; $settings.tex_lod_scale_global = 'default' }
    elseif ($VramBytes -lt 15GB) { $tier = '12 GB' }
    else { $tier = '16 GB or more'; $validated = $true }
    if ($Integrated -or $Older -or $VramBytes -le (8GB + 512MB)) {
        # The picture V3.1.0 gave (no higher, no lower).
        $settings.upscaler_mode = 'quality'; $settings.motion_blur = 'off'
        $settings.directional_shadow_quality = 'medium'; $settings.local_shadow_quality = 'medium'
    }
    $reduced = $settings.ray_tracing -ne 'full' -or $settings.tex_lod_scale_global -ne '1.5' -or $settings.texture_detail -ne 'default'
    @{ Tier = $tier; Validated = $validated; Reduced = $reduced; Settings = $settings }
}

function Set-BogdyEngineEnvironment {
    <#
    .SYNOPSIS
        Sets this start's BOGDY_ environment, the same for PLAY_AMD.ps1 and PREPARE_AMD.ps1.
    .PARAMETER Root
        The release folder (victory-amd.exe, fsr\).
    .PARAMETER Cache
        BOGDY_CACHE_DIR.
    .PARAMETER Data
        BOGDY_DATA_DIR (saves and settings).
    .PARAMETER GameDirectory
        BOGDY_GAME_DIR, when known.
    .OUTPUTS
        The vendor the values were chosen for: AMD, NVIDIA or OTHER.
    #>
    [CmdletBinding()]
    [OutputType([string])]
    param(
        [Parameter(Mandatory)][string]$Root,
        [Parameter(Mandatory)][string]$Cache,
        [Parameter(Mandatory)][string]$Data,
        [string]$GameDirectory,
        # The launcher's texture room (50-97; 80 = unchanged) and texture profile. The texture profile
        # (BOGDY_MIP_BIAS) shapes the pipeline manifest identity, so PLAY and PREPARE must pass the same;
        # the room (BOGDY_VRAM_TARGET_PCT) is runtime-only (pipeline\manifest.rs RUNTIME_ONLY).
        # Unset: VICTORY_TEXTURE_ROOM_PERCENT / VICTORY_TEXTURE_PROFILE from the launcher.
        [Nullable[int]]$TextureRoomPercent,
        [string]$TextureProfile
    )
    if ($null -eq $TextureRoomPercent -and "$env:VICTORY_TEXTURE_ROOM_PERCENT" -match '^\d{1,2}$') { $TextureRoomPercent = [int]$env:VICTORY_TEXTURE_ROOM_PERCENT }
    if ($null -ne $TextureRoomPercent -and ($TextureRoomPercent -lt 50 -or $TextureRoomPercent -gt 97)) { throw "TextureRoomPercent $TextureRoomPercent is outside 50-97" }
    if ([string]::IsNullOrWhiteSpace($TextureProfile)) { $TextureProfile = if ("$env:VICTORY_TEXTURE_PROFILE" -match '^[a-z-]{1,40}$') { $env:VICTORY_TEXTURE_PROFILE } else { 'default' } }
    # 1. The caller's own switches that the engine reads survive (issue #170); the rest is cleared.
    $engine = Get-BogdyEngineSwitch -ScriptsDirectory $PSScriptRoot
    $kept = @{}; $dropped = [System.Collections.Generic.List[string]]::new()
    foreach ($item in @(Get-ChildItem env:BOGDY_* -ErrorAction SilentlyContinue)) {
        $name = $item.Name.ToUpperInvariant()
        # A path may hold any letter: with an accent in the Windows user name the player's bindings.ini was dropped here.
        $valid = if ($name -in 'BOGDY_MNK_BINDINGS', 'BOGDY_MODS_DIR') { '^[^\x00-\x1F\x7F]{1,1024}\z' } else { '^[\x20-\x7E]{1,1024}$' }
        if ($name -in $engine -and $name -notin $script:BogdyOwnedSwitches -and "$($item.Value)" -match $valid) { $kept[$name] = $item.Value }
        elseif ($name -notin $script:BogdyOwnedSwitches) { $dropped.Add($name) }
        Remove-Item "env:$($item.Name)"
    }
    if ($dropped.Count) { Write-Host "Not read by this engine, dropped: $($dropped -join ' ')" }
    foreach ($name in $kept.Keys) { Set-Item "env:$name" $kept[$name] }
    if ($kept.Count) { Write-Host "Your switches kept: $(($kept.Keys | Sort-Object | ForEach-Object { "$_=$($kept[$_])" }) -join ' ')" }

    # 2. The launcher's Play page choices (validated; the engine reads every key, CHECK_SWITCHES.ps1 checks it).
    # (V3.0: its game menu options are no longer sent here; the launcher writes settings.ini.)
    $rtAsked = $false
    if ($env:VICTORY_LAUNCHER_SWITCHES) {
        foreach ($kv in $env:VICTORY_LAUNCHER_SWITCHES.Split(';')) {
            $k, $v = $kv.Split('=', 2)
            if ($null -eq $v) { continue }
            if ($k -in @('XESS_FG', 'HDR') -and $v -match '^[A-Za-z0-9.]{1,8}$') { Set-Item "env:BOGDY_$k" $v }
            # V2.5: the launcher's frame generator is this start's value (BOGDY_FRAME_GENERATOR_START): the F10 row is no
            # longer locked and the player's own change in the menu is kept in settings.ini.
            elseif ($k -eq 'FRAME_GENERATOR' -and $v -match '^[A-Za-z0-9.]{1,8}$') { $env:BOGDY_FRAME_GENERATOR_START = $v }
            elseif ($k -eq 'RT' -and $v -cmatch '^(hardware|off)$') { $env:BOGDY_RT = $v; $rtAsked = $v -eq 'hardware' }
            # The launcher's output size: used exactly, over the picture mode's and the F10 menu's.
            elseif ($k -eq 'RESOLUTION' -and $v -cmatch '^\d{3,4}x\d{3,4}$') {
                if ([string]::IsNullOrWhiteSpace($env:BOGDY_RESOLUTION)) { $env:BOGDY_RESOLUTION = $v; $env:VICTORY_RESOLUTION_SOURCE = 'picked' }
            }
            # V3.0: the launcher's render scale and frame generation are rows of settings.ini (one source of
            # settings): the engine no longer reads BOGDY_<X>_DEFAULT, so an old launcher's keys are taken and left.
            elseif ($k -in @('UPSCALER_SCALE', 'FRAME_GENERATION')) { }
            # The vendor whose card a hybrid laptop runs on (V2.8: AMD only; the retired NVIDIA value and
            # MFG_UNLOCKER are no longer taken).
            elseif ($k -eq 'GPU_VENDOR' -and $v -match '^AMD$') { Set-Item "env:BOGDY_$k" $v }
            # The vehicle camera's auto-center (on|off); auto, the launcher's default, sends nothing and leaves it to
            # the F10 menu / bindings.ini (a change there wins for the run).
            elseif ($k -eq 'VEHICLE_AUTO_CENTER' -and $v -match '^(on|off)$') { Set-Item "env:BOGDY_$k" $v.ToLowerInvariant() }
            elseif ($k -eq 'VEHICLE_AUTO_CENTER') { }
            elseif ($k -eq 'REVERB_BYPASS' -and $v -eq '1') { $env:BOGDY_REVERB_BYPASS = '1' }
            # The launcher's Ultrawide On / Off; Auto, its default, sends nothing and leaves it to the F10 menu.
            elseif ($k -eq 'ULTRAWIDE' -and $v -cmatch '^(on|off)$') { $env:BOGDY_ULTRAWIDE = $v }
            # The title's stream budget (lower only; 0 = the title's own) and the card budget the layer goes by
            # (--card-budget), both in MB: PLAY_AMD.ps1 turns them into the engine's arguments.
            elseif ($k -eq 'STREAM_BUDGET_MB' -and $v -match '^\d{1,5}$') { $env:VICTORY_STREAM_BUDGET_MB = $v }
            elseif ($k -eq 'CARD_BUDGET_MB' -and $v -match '^\d{1,6}$') { $env:VICTORY_CARD_BUDGET_MB = $v }
            # The launcher's VRAM/texture room (AMD path; the engine logs each).
            elseif ($k -in @('VRAM_TARGET_PCT', 'AMD_VRAM_PCT') -and $v -match '^\d{1,2}$') { Set-Item "env:BOGDY_$k" $v }
            elseif ($k -eq 'KEPT_MIPS_MB' -and $v -match '^\d{1,5}$') { $env:BOGDY_KEPT_MIPS_MB = $v }
            elseif ($k -eq 'DSTORAGE_WORKERS' -and $v -match '^\d{1,2}$') { $env:BOGDY_DSTORAGE_WORKERS = $v }
            elseif ($k -eq 'INFLATE_CACHE_MB' -and $v -match '^\d{1,4}$') { $env:BOGDY_INFLATE_CACHE_MB = $v }
            elseif ($k -eq 'VRAM_GUARD' -and $v -match '^[01]$') { $env:BOGDY_VRAM_GUARD = $v }
            # V2.8: the launcher's "Preset PS5 (calidad)" button (AMD only in the engine; 0 turns off a file's bogdy_preset = ps5).
            elseif ($k -eq 'PRESET_PS5' -and $v -cmatch '^(0|1|on|off)$') { $env:BOGDY_PRESET_PS5 = $v }
        }
    }

    # 3. Folders and switches for every card.
    $oldCache = Join-Path (Split-Path -Parent $Cache) ('la' + 'rp-cache')
    if ((Test-Path -LiteralPath $oldCache) -and -not (Test-Path -LiteralPath $Cache)) { Rename-Item -LiteralPath $oldCache -NewName (Split-Path -Leaf $Cache) }
    $env:BOGDY_CACHE_DIR = $Cache
    $env:BOGDY_DATA_DIR = $Data
    # One spelling for PLAY and PREPARE (the value is part of the identity).
    if ($GameDirectory) { $env:BOGDY_GAME_DIR = (Get-Item -LiteralPath $GameDirectory -ErrorAction Stop).FullName.TrimEnd('\') }
    $env:BOGDY_FSR_PATH = Join-Path $Root 'fsr'
    # (BOGDY_DS_TRIGGERS is no longer set here: the engine's default is on and the F10 DualSense row changes it.)
    # (Nor BOGDY_PROMPTS: the variable wins over bindings.ini, so the player's "Prompts =" choice there or in
    # F10 -> Controls was never applied; with neither set the engine already uses auto.)
    foreach ($pair in @(, @('BOGDY_PRELOAD_THREADS', 'max'))) {
        if ([string]::IsNullOrWhiteSpace([Environment]::GetEnvironmentVariable($pair[0]))) { Set-Item "env:$($pair[0])" $pair[1] }
    }
    # The launcher's 'detail' profiles have no mip bias since V2.1; the test profiles keep -0.5 (the only
    # part of them this engine reads). Every card.
    if ($TextureProfile -notin 'default','detail','detail-and-streaming') {
        $env:BOGDY_MIP_BIAS = '-0.5'
        Write-Host 'Texture test: mip bias -0.5'
        $biasRow = Get-BogdySavedSetting -Data $Data -Key 'mip_bias'
        if ($biasRow -and $biasRow -ne 'default') { Write-Host "Texture test without effect: mip_bias = $biasRow in settings.ini wins over it (put it back to default for the test)." }
    }

    $vendor = Get-BogdyGpuVendor -Requested $env:BOGDY_GPU_VENDOR
    # V2.6: the engine takes BOGDY_GPU_VENDOR as the maker whose card it runs on (a dedicated card before an integrated one).
    # A wrong request (AMD from a launcher that knows no Intel) is corrected: INTEL for an Intel card (a Ryzen's own graphics
    # beside an Arc no longer wins), nothing for other cards. AMD and NVIDIA keep what was set (or nothing).
    if ($vendor -eq 'INTEL') { $env:BOGDY_GPU_VENDOR = 'INTEL' }
    elseif ($vendor -eq 'OTHER' -and -not [string]::IsNullOrWhiteSpace($env:BOGDY_GPU_VENDOR)) { Remove-Item Env:\BOGDY_GPU_VENDOR }
    elseif ($vendor -in 'AMD', 'NVIDIA' -and -not [string]::IsNullOrWhiteSpace($env:BOGDY_GPU_VENDOR) -and $env:BOGDY_GPU_VENDOR -ne $vendor) { $env:BOGDY_GPU_VENDOR = $vendor }
    # The engine takes the start value (BOGDY_FRAME_GENERATOR_START) on AMD alone: any other card keeps the old fixed variable.
    if ($vendor -ne 'AMD' -and $env:BOGDY_FRAME_GENERATOR_START) { $env:BOGDY_FRAME_GENERATOR = $env:BOGDY_FRAME_GENERATOR_START; $env:BOGDY_FRAME_GENERATOR_START = $null }
    # First start (PREPARE or PLAY), every card: this release's tested settings, never written over a player's own
    # file. A card that is not AMD's gets only those no vendor's measurements stand behind.
    $defaultSettings = Join-Path $PSScriptRoot 'default-settings.ini'
    $titleData = Join-Path $Data '7952987A'
    $settingsFile = Join-Path $titleData 'settings.ini'
    $hasSettings = Test-Path -LiteralPath $settingsFile
    $settings = if (Test-Path -LiteralPath $defaultSettings -PathType Leaf) { Get-Content -LiteralPath $defaultSettings -Raw -Encoding UTF8 }
    # V3.1 Deluxe: a file with only a few rows (what the launcher saved) never got the tested settings and gets them now,
    # once; the rows it has are the player's and stay as they are.
    $partial = $settings -and $hasSettings -and (Test-BogdyPartialSetting -TitleData $titleData -Template $settings)
    if ($settings -and (-not $hasSettings -or $partial)) {
        # A screen of 1080 lines or fewer renders at its own size, not at 1440p.
        $height = 0
        try { $height = [int](Get-CimInstance Win32_VideoController -ErrorAction Stop | Measure-Object CurrentVerticalResolution -Maximum).Maximum } catch {}
        if ($height -gt 0 -and $height -le 1080) { $settings = $settings -replace '(?m)^resolution = 2560x1440', 'resolution = 1920x1080' }
        # Those picks were tested on Radeon: a card that is not AMD's keeps the engine's own for these. V2.8: a hybrid PC
        # (an AMD adapter beside another maker's card) runs on its AMD card, so it takes them too.
        $adapterNames = [string[]]@()
        try { $adapterNames = [string[]]@((Get-CimInstance Win32_VideoController -ErrorAction Stop).Name) } catch {}
        $card = $adapterNames -join ' '
        if ($vendor -ne 'AMD') {
            $settings = $settings -replace '(?m)^(upscaler|upscaler_sharpening|fsr_version|frame_generator|ray_tracing|antilag2|reflex|directional_shadow_quality|local_shadow_quality|reflection_quality|tex_lod_scale_global|image_preset) = [^\r\n]+', '$1 = default' `
                -replace '(?m)^upscaler_mode = [^\r\n]+', 'upscaler_mode = quality'
        }
        else {
            # V2.7: the AMD picks that ask for card memory go by the card's own memory (Get-BogdyFirstInstallPlan). 15 GiB
            # or more and an unknown size get the template as it is; said in the console either way.
            # VICTORY_VRAM_SAVING=0 does not turn this off: that switch is about the memory variables of a start (kept
            # mips, card memory target), and these are picture settings written once, which the F10 menu changes.
            $firstBytes = Get-BogdyCardMemoryBytes
            $class = Get-BogdyCardClass -Names $adapterNames -DedicatedBytes $firstBytes
            $plan = Get-BogdyFirstInstallPlan -VramBytes $firstBytes -Integrated:$class.Integrated -Older:$class.Older
            foreach ($key in $plan.Settings.Keys) {
                $settings = $settings -replace "(?m)^$([regex]::Escape($key)) = [^\r\n]+", "$key = $($plan.Settings[$key])"
            }
            $size = if ($firstBytes -gt 0) { "$([Math]::Round($firstBytes / 1GB, 1)) GiB of its own" } else { 'size unknown' }
            $picks = ($plan.Settings.Keys | ForEach-Object { "$_ = $($plan.Settings[$_])" }) -join ', '
            $note = if ($plan.Validated -and $firstBytes -gt 0 -and !$class.Older) { 'tried on one card of this size, an RX 9060 XT' }
                elseif ($plan.Reduced) { 'chosen to use less card memory; an estimate, not tried on a card of this size' }
                else { 'an estimate, not tried on such a card' }
            Write-Host "$(if ($partial) { 'Settings to fill in' } else { 'First install' }), AMD card ($size$(if ($class.Evidence) { "; $($class.Evidence)" })): settings tier '$($plan.Tier)': $picks ($note; the F10 menu changes each)."
        }
        # 3.1.1: a file of a few rows that was already played with keeps the picture it had (V3.1.0 left those rows at the
        # title's own): the new, higher settings are for first installs. Its owner picks "Highest quality" to get them.
        if ($partial -and (Test-BogdyPlayed -TitleData $titleData)) {
            $settings = $settings -replace '(?m)^(image_preset|directional_shadow_quality|local_shadow_quality|reflection_quality) = [^\r\n]+', '$1 = default' `
                -replace '(?m)^upscaler_mode = [^\r\n]+', 'upscaler_mode = quality'
            Write-Host 'This settings.ini was played with before: its picture quality stays as it was (F10, Image preset, Highest quality raises it).'
        }
        # Radeon before RDNA 2 (no DP4a on most; XeSS frame generation untested there): FSR 3.1's.
        if ($vendor -eq 'AMD' -and (Test-BogdyOlderRadeon $card)) { $settings = $settings -replace '(?m)^frame_generator = xess', 'frame_generator = fsr' }
        New-Item -ItemType Directory -Force $titleData | Out-Null
        if ($partial) {
            # V3.1.0 never wrote to such a file: one that cannot be written must not stop the start. Tried again next time.
            try {
                $own = Get-Content -LiteralPath $settingsFile -Raw -Encoding UTF8 -ErrorAction Stop
                $settings = Merge-BogdySetting -Template $settings -Own $own
                Set-BogdySettingFile -Path $settingsFile -Backup "$settingsFile.bak-first" -Text $settings
                $ownRows = Get-BogdySettingsRow $own
                $allRows = Get-BogdySettingsRow $settings
                $main = @('resolution', 'frame_generation', 'ray_tracing' | Where-Object { $allRows.Contains($_) -and -not $ownRows.Contains($_) } | ForEach-Object { "$_ = $($allRows[$_].Value)" })
                Write-Host "settings.ini had only $($ownRows.Count) row(s): the tested settings fill in the rest, once$(if ($main) { ", among them $($main -join ', ')" }). Yours stay: $(($ownRows.Keys | ForEach-Object { "$_ = $($ownRows[$_].Value)" }) -join ', '). F10 changes each; to go back, copy settings.ini.bak-first over settings.ini."
                New-Item -ItemType File -Path (Join-Path $titleData 'victory-tested-settings-v23') -Force | Out-Null
            } catch { Write-Host "settings.ini could not be completed with the tested settings ($_); the start goes on with the file as it is." }
        }
        else {
            Set-Content -LiteralPath $settingsFile -Value $settings -NoNewline -Encoding utf8NoBOM
            New-Item -ItemType File -Path (Join-Path $titleData 'victory-tested-settings-v23') -Force | Out-Null
        }
    }
    elseif ($vendor -eq 'AMD') {
        Update-BogdyTestedSetting -TitleData $titleData -CardMB ([long]((Get-BogdyCardMemoryBytes) / 1MB))
    }
    # The output size (every card), after the first-run copy so a first start reads it too. The launcher's picture
    # mode (VICTORY_PICTURE_MODE) gives its own, a size the player picked in the F10 menu wins over it.
    Set-BogdyOutputSize -Data $Data
    # V3.0: the launcher's ray tracing On no longer raises an 'off' preset through VICTORY_F10_START: the engine
    # does not read it (one source of settings, docs/settings-v3.md); settings.ini's ray_tracing row decides.
    # Audit A #2: a launcher older than 2.2.0 writes no settings.ini, so its choices go as VICTORY_FORCE_<KEY> (this
    # session only; a caller's own VICTORY_FORCE_<KEY> wins). The catalog should still ask for launcher 2.2.0.
    if (Test-BogdyLegacyLauncher -Switches $env:VICTORY_LAUNCHER_SWITCHES -F10Start $env:VICTORY_F10_START -Version $env:VICTORY_LAUNCHER_VERSION) {
        $savedRt = Get-BogdySavedSetting -Data $Data -Key 'ray_tracing'
        $raiseTo = 'full'
        if ($rtAsked -and $savedRt -eq 'off' -and $vendor -eq 'AMD') {
            $rtNames = [string[]]@()
            try { $rtNames = [string[]]@((Get-CimInstance Win32_VideoController -ErrorAction Stop).Name) } catch {}
            $rtBytes = Get-BogdyCardMemoryBytes
            $raiseTo = (Get-BogdyFirstInstallPlan -VramBytes $rtBytes -Integrated:(Get-BogdyCardClass -Names $rtNames -DedicatedBytes $rtBytes).Integrated).Settings.ray_tracing
        }
        $legacy = Get-BogdyLegacyLauncherForce -Switches $env:VICTORY_LAUNCHER_SWITCHES -F10Start $env:VICTORY_F10_START -PresetPs5 $env:BOGDY_PRESET_PS5 `
            -PictureMode $env:VICTORY_PICTURE_MODE -SavedRayTracing $savedRt -RaiseTo $raiseTo
        $forced = [System.Collections.Generic.List[string]]::new()
        foreach ($key in $legacy.Keys) {
            $var = "VICTORY_FORCE_$key"
            if ([string]::IsNullOrWhiteSpace([Environment]::GetEnvironmentVariable($var))) { Set-Item "env:$var" $legacy[$key]; $forced.Add("$($key.ToLowerInvariant())=$($legacy[$key])") }
        }
        $from = if ($env:VICTORY_LAUNCHER_VERSION) { "launcher $($env:VICTORY_LAUNCHER_VERSION)" } else { 'a launcher older than 2.2.0' }
        Write-Host "Started by $($from): it writes no settings.ini, so its choices are forced for this start (VICTORY_FORCE_<KEY>): $(if ($forced.Count) { $forced -join ', ' } else { 'none' }). Launcher 2.2.0 keeps them in settings.ini."
    }
    elseif ($rtAsked) { Write-Host "Ray tracing on (launcher): BOGDY_RT=hardware; the preset is the ray_tracing row of settings.ini (F10, launcher, Bogdy Menu)." }
    $pictureMode = Get-BogdyPictureMode -Name $env:VICTORY_PICTURE_MODE
    if ($pictureMode) {
        Write-Host "Picture mode $($env:VICTORY_PICTURE_MODE): Xbox $($pictureMode.Console), output size $(if ($env:BOGDY_RESOLUTION) { $env:BOGDY_RESOLUTION } else { "the title's own" })."
    }
    # 4. AMD only. A value the caller set wins (0 turns a switch off).
    if ($vendor -ne 'AMD') {
        Write-Host "Card: $vendor; the engine's own defaults (no AMD-only settings)"
        if ($vendor -eq 'INTEL') { Write-Host 'Intel graphics support is experimental: not tested on Intel hardware by this project. Ray tracing off is left as it is; no AMD value is set.' }
        # V2.6, NVIDIA only, opt-in (VICTORY_NV_SAFE_VRAM=1): the 1-5 minute device removals (#20, #23, #26)
        # came at 70-98% of the card budget with ~1.4 GB already in shared memory. Turns on the VRAM guard and
        # aims at 85% of the budget instead of the engine's default. A value the caller set wins. Not tried on
        # an NVIDIA card by this project.
        if ($vendor -eq 'NVIDIA' -and "$env:VICTORY_NV_SAFE_VRAM" -eq '1') {
            if ([string]::IsNullOrWhiteSpace($env:BOGDY_VRAM_GUARD)) { $env:BOGDY_VRAM_GUARD = '1' }
            if ([string]::IsNullOrWhiteSpace($env:BOGDY_VRAM_TARGET_PCT)) { $env:BOGDY_VRAM_TARGET_PCT = '85' }
            Write-Host "NVIDIA safe VRAM (VICTORY_NV_SAFE_VRAM=1, experimental): guard $env:BOGDY_VRAM_GUARD, target $env:BOGDY_VRAM_TARGET_PCT% of the budget"
        }
        return $vendor
    }
    # V2.3: ray tracing fully off hung an RX 9060 XT (DEVICE_HUNG). From RDNA 2 on, 'off' (launcher or F10)
    # runs the title's lowest ray-tracing preset instead.
    $rtOff = $env:BOGDY_RT -eq 'off'
    # V3.0 on, settings.ini wins over BOGDY_RT, so a host_ray_tracing = off in the file is looked for whatever the
    # variable says, and is overruled for this start by VICTORY_FORCE_HOST_RAY_TRACING (#342, #452): BOGDY_RT=hardware
    # alone no longer kept the engine from the full off.
    $rtOffFromFile = [bool](Get-ChildItem -LiteralPath $Data -Directory -ErrorAction SilentlyContinue |
            ForEach-Object { Join-Path $_.FullName 'settings.ini' } | Where-Object { Test-Path -LiteralPath $_ -PathType Leaf } |
            Where-Object { "$(Read-BogdySettingText -Path $_)" -split '\r\n|\n|\r' -match '^\s*host_ray_tracing\s*=\s*off\s*([;#].*)?$' })
    if ([string]::IsNullOrWhiteSpace($env:BOGDY_RT)) { $rtOff = $rtOffFromFile }
    $cardNames = try { (Get-CimInstance Win32_VideoController -ErrorAction Stop).Name -join ' ' } catch { '' }
    # A file that could not be read may say off, and the engine may read it a moment later: the default, hardware, is forced.
    if ($script:BogdyUnreadSettings.Count -and "$env:VICTORY_RT_TRUE_OFF" -ne '1' -and -not (Test-BogdyOlderRadeon $cardNames) -and
        [string]::IsNullOrWhiteSpace($env:VICTORY_FORCE_HOST_RAY_TRACING)) { $env:VICTORY_FORCE_HOST_RAY_TRACING = 'hardware' }
    # VICTORY_RT_TRUE_OFF=1 keeps the full off, to reproduce the hang with BOGDY_D3D12_DRED=1.
    if (($rtOff -or $rtOffFromFile) -and "$env:VICTORY_RT_TRUE_OFF" -ne '1' -and -not (Test-BogdyOlderRadeon $cardNames)) {
        # A caller's own VICTORY_FORCE_<KEY> wins. settings.ini itself is not changed.
        if ($rtOffFromFile -and [string]::IsNullOrWhiteSpace($env:VICTORY_FORCE_HOST_RAY_TRACING)) { $env:VICTORY_FORCE_HOST_RAY_TRACING = 'hardware' }
        if ($rtOff) {
            $env:BOGDY_RT = 'hardware'
            $env:BOGDY_RT_PRESET = 'off'
            # Off only by the variable: the ray_tracing row of settings.ini decides, as since V3.0.
            if ($rtOffFromFile -and [string]::IsNullOrWhiteSpace($env:VICTORY_FORCE_RAY_TRACING)) { $env:VICTORY_FORCE_RAY_TRACING = 'off' }
            $rtRow = Get-BogdySavedSetting -Data $Data -Key 'ray_tracing'
            if (-not $rtOffFromFile -and $rtRow -match '^(lite|full)$' -and [string]::IsNullOrWhiteSpace($env:VICTORY_FORCE_RAY_TRACING)) {
                Write-Host "Ray tracing: BOGDY_RT=off no longer decides; ray_tracing = $rtRow in settings.ini does (VICTORY_FORCE_RAY_TRACING=off turns it off for one start)."
            }
            else { Write-Host 'Ray tracing off: the lowest preset (full off hangs some Radeon cards).' }
        }
    }
    $amd = [ordered]@{
        # 32-lane waves: half the driver's compile time of the long compute pipelines (RX 9060 XT).
        'BOGDY_HOST_MAX_WAVE' = '32'
        # V2.3 (user-tested): roads streamed in late without stopping; more staging and the decode
        # workers above normal priority.
        'BOGDY_DSTORAGE_STAGING_MB' = '256'
        'BOGDY_DSTORAGE_PRIORITY' = 'above'
        # V2.4 (user-tested twice on a 6c/12t Ryzen: 0.9 hitches over 100 ms per minute against 2.5; roads and picture unchanged):
        # the translator a submission waits for, and the thread that rewrites a global table, run one step higher while they
        # are waited for, and the decode workers let them go first. No change of quality; each is switchable below.
        'BOGDY_THIN_BOOST' = 'highest'
        'BOGDY_THIN_REWRITE_BOOST' = '1'
        'BOGDY_DSTORAGE_YIELD_MS' = '4'
        # Diagnostic line (who finished last) for any submission that waits 30 ms or more; other cards: off.
        'BOGDY_THIN_SLOW_MS' = '30'
        # FSR frame generation without AMD's own swap chain (the layer's own pacer): up to V2.6.0 HUD and text showed
        # doubled under AMD's. V2.7: still the path of every Radeon older than an RX 9000; an RX 9000 gets AMD's swap
        # chain below (with the colour without the interface handed to it). BOGDY_FSR_FG_PROXY set by hand wins.
        'BOGDY_FSR_FG_PROXY' = '0'
        # V1.3 CPU savings, off in the engine by default.
        'BOGDY_OPT_VIEW_MIRROR' = '1'
        'BOGDY_OPT_RELEASE_HELD' = '1'
        # V2.1 test3 (user-tested): the fed heap's queue per announcing thread and a core of its own for the
        # title's main thread; cold work skipped.
        'BOGDY_FEED_QUEUES' = '1'
        'BOGDY_CORE_THREADS' = 'main'
        'BOGDY_COLD_SKIP' = '1'
        # V2.7 (user-tested 18-12-2026 run M, RX 9060 XT, against the V2.7 defaults of run A: title 28.4 -> 36.3 fps,
        # 1% low 17.8 -> 23.4, hitches of 65 ms or more 5.5 -> 1.7 a minute, far trees better). Run-time only (no PREPARE),
        # no change of picture or textures; each is switchable (0 turns it off).
        'BOGDY_EMPTY_LIST_FAST' = '1'
        'BOGDY_HIRES_SLEEP' = '1'
        'BOGDY_CONST_BARRIER_MERGE' = '1'
        'BOGDY_IDLE_SCRATCH_FREE' = '1'
        'BOGDY_EMPTY_HEAP_RELEASE_S' = '10'
        'BOGDY_AMD_KEPT_GHOSTS' = '1'
        'BOGDY_CARD_HEAP_AHEAD' = '1'
        'BOGDY_ASYNC_SAVES' = '1'
        'BOGDY_RETIRE_HOLD' = '1'
    }
    # V2.7 (user-tested 18-12-2026 run M): frame generation through AMD's swap chain (the driver's pacing) with the colour
    # without the interface handed to it, so HUD and text are not doubled. Only on an RX 9000 (RDNA 4, FSR 4's frame
    # generation: where the engine itself defaults to AMD's swap chain, crates\bogdy-gpu\src\fsrfg_proxy.rs proxy_asked)
    # and the one tested; an older Radeon keeps the layer's own pacer and no hudless copy, as in V2.6.0. By the names
    # of the AMD adapters only (a GeForce beside it does not count). A value you set wins.
    $amdNames = try {
        @(Get-CimInstance Win32_VideoController -ErrorAction Stop | Where-Object { "$($_.PNPDeviceID)" -match 'VEN_1002' } | ForEach-Object { "$($_.Name)" }) -join ' '
    } catch { '' }
    if ($amdNames -match 'RX\s*9\d{3}|PRO\s+R9\d{3}') {
        # V3.1 (#460): 'auto', not '1'. The engine reads any value but 0/off/1/on as "not said" (fsrfg_proxy.rs
        # proxy_switch) and then makes AMD's swap chain on an RX 9000 as before, unless the "Bogdy" frame generator
        # (3x/4x, on the layer's own pacer) is chosen in settings.ini; a '1' here won over that choice, so every RX 9000
        # ran Bogdy as FSR 2x. A 0 or 1 you set still wins.
        $amd['BOGDY_FSR_FG_PROXY'] = 'auto'
        $amd['BOGDY_FSR_HUDLESS'] = '1'
        $amd['BOGDY_FSR_FG_PROXY_HUDLESS'] = '1'
        # settings.ini wins over the variable above: the 'off' our own template wrote is taken back once.
        Update-BogdyHudlessSetting -TitleData $titleData
        Write-Host 'Frame generation: AMD''s swap chain with the HUD kept out of it (RX 9000; BOGDY_FSR_FG_PROXY=0 brings the layer''s own pacer back).'
    }
    # V2.1 (user-tested on a 6c/12t Ryzen): 6 sub-render workers (engine: 8) on 12 logical processors or fewer.
    # V2.7: not scaled further down for fewer cores. 6 is the engine's lowest count above the title's own 5
    # (apps\bogdy\src\subrender.rs: default_workers clamps to BUILT + 1, and an asked 5 or less leaves the title as built,
    # and its async compute not turned off: a different path, one the AMD defaults never take). The engine's own default
    # is this same 6 up to 13 logical processors, so a 4-core CPU gets 6 with or without this line.
    # V2.8 (not a default, A/B pending): a fork (clancy-larp 9e2a2b8) saw every lit tower window at night go dark for one
    # frame every few seconds on an RX 9000 with added recording threads, confirmed by a player on an RX 9060 XT, and
    # keeps the title's own 5 there. Not seen in this project's own runs; 6 was user-tested faster on a 6c/12t Ryzen.
    # BOGDY_SUBRENDER_WORKERS=5 (a value you set wins, line below) is the test: night city for the windows, day road for FPS.
    $logicalProcessors = [Environment]::ProcessorCount
    if ($logicalProcessors -le 12) { $amd['BOGDY_SUBRENDER_WORKERS'] = '6' }
    if ($amdNames -match 'RX\s*9\d{3}|PRO\s+R9\d{3}' -and $logicalProcessors -le 12 -and [string]::IsNullOrWhiteSpace($env:BOGDY_SUBRENDER_WORKERS)) {
        Write-Host 'Sub-render workers: 6 (RX 9000). If tower windows blink dark at night, try BOGDY_SUBRENDER_WORKERS=5 (the title''s own count).'
    }
    if ($logicalProcessors -lt 12) {
        Write-Host "Sub-render workers: 6 on $logicalProcessors logical processors (tested on 12): the engine has no lower count but the title's own 5 (BOGDY_SUBRENDER_WORKERS=5, not tested)."
    }
    # VRAM saving (V1.8/V2.1, user-tested): kept mip levels capped at 1024 MB, card memory target 88%.
    # V2.3: 2048 MB from 15 GB on: at 1024 a 16 GB card dropped thousands of kept textures every 5 s
    # (#168); pressure past the target still trims them.
    # VICTORY_VRAM_SAVING=0 turns it off.
    $vramSaving = "$env:VICTORY_VRAM_SAVING" -notmatch '^\s*0\s*$'
    # V2.5: by the card's own memory (Get-BogdyVramPlan): 8 GiB or less leaves the kept-mip cap to the engine
    # (target/24, 128-512 MB); the card memory target stays 88% on every card. Picture settings are not touched.
    $vramBytes = $(if ($vramSaving) { Get-BogdyCardMemoryBytes } else { 0L })
    $keptMips = (Get-BogdyVramPlan -VramBytes $vramBytes -RamGb 0).KeptMipsMB
    if ($vramSaving) { if ($keptMips) { $amd['BOGDY_KEPT_MIPS_MB'] = $keptMips }; $amd['BOGDY_VRAM_TARGET_PCT'] = '88' }
    # Frame generation pacing tuning, as the tested V2.2 road profile. The engine reads it in one place only, when it
    # hands its swap chain to AMD's (crates\bogdy-gpu\src\fsrfg_proxy.rs: wrap -> tune_pacing, after proxy_asked()), so
    # with BOGDY_FSR_FG_PROXY=0 above it did nothing: up to V2.6.0 it was set on every start all the same. V2.7 sets it
    # only where AMD's swap chain can be made, read as the engine reads the switch (proxy_switch: trimmed, by case):
    # not set (the 0 above) and 0 or off are the layer's own pacer; 1 and on are AMD's; any other value a caller left
    # (auto, OFF) is "not said" to the engine, which then takes AMD's on an RX 9000, so the tuning is set for it too.
    # Kept on every start as in V2.6.0 after all (it is inert without AMD's swap chain): a caller who turns the proxy on by
    # any spelling still gets the tuning, and since V2.7 (user-tested 18-12-2026 run M) an RX 9000 runs AMD's swap chain
    # by default (above), where it acts.
    $amd['BOGDY_FSR_FG_PACING_TUNING'] = '1'
    # V2.5: deferred pipeline compilation (a first draw of a pipeline not made also asks, in the background, for those that
    # share its vertex or mesh shader; the menu holds only for the pipelines drawn in earlier runs) saves driver memory, so it is
    # a default ONLY on an AMD card of 8.5 GiB or less. On a bigger card every pipeline is made at the start (as the V2.5 test1 A,
    # which showed the trees better in play). A value you set (BOGDY_PIPELINE_FAMILY / BOGDY_PIPELINE_HOLD) always wins;
    # BOGDY_PIPELINE_FAMILY=0 (or off/false/no) turns the pair off. Run-time only: the cache identity does not change.
    $cardBytes = Get-BogdyCardMemoryBytes
    $smallCard = $cardBytes -gt 0 -and $cardBytes -le (8GB + 512MB)
    if ($smallCard) {
        $amd['BOGDY_PIPELINE_FAMILY'] = '1'
        $amd['BOGDY_PIPELINE_HOLD'] = 'drawn'
        Write-Host "Pipelines: card of $([Math]::Round($cardBytes / 1GB, 1)) GiB (8.5 GiB or less): deferred compilation on to save VRAM (BOGDY_PIPELINE_FAMILY=1, BOGDY_PIPELINE_HOLD=drawn; set yours to change it)."
    }
    else { Write-Host "Pipelines: card of $([Math]::Round($cardBytes / 1GB, 1)) GiB (over 8.5 GiB or unknown): every pipeline is made at the start; BOGDY_PIPELINE_FAMILY and BOGDY_PIPELINE_HOLD are left unset (set them yourself to defer)." }
    if ("$env:BOGDY_PIPELINE_FAMILY" -match '^\s*(0|off|false|no)\s*$') { $amd.Remove('BOGDY_PIPELINE_HOLD') }
    foreach ($name in $amd.Keys) {
        if ([string]::IsNullOrWhiteSpace([Environment]::GetEnvironmentVariable($name))) { Set-Item "env:$name" $amd[$name] }
    }
    # V2.2 preload (AMD): with 16 GB of RAM or more the pipelines drawn in
    # earlier sessions stay made and every non-depth-tested one is preloaded at the start, so nothing is made again
    # in play; 32 GB or more also keeps the quad variants. The player is held until all are made
    # (BOGDY_PRELOAD_HOLD, the engine's default). A value the caller set wins.
    $ramGb = [Math]::Round((Get-BogdyRamBytes) / 1GB)
    # V2.5: only a card of 8.5 GiB or less keeps none of this (driver memory); above it, V2.4 as it was. See Get-BogdyVramPlan.
    # V2.6 opt-in (PR #55): VICTORY_QUAD_LEAN=1 keeps the quad variants only on a card of 20 GiB or more (less driver memory).
    $quadLean = "$env:VICTORY_QUAD_LEAN" -match '^\s*(1|on|true|yes)\s*$'
    if ($quadLean) { Write-Host 'Quad variants: only on a card of 20 GiB or more (VICTORY_QUAD_LEAN=1).' }
    $preload = (Get-BogdyVramPlan -VramBytes $vramBytes -RamGb $ramGb -QuadLean:$quadLean).Preload
    foreach ($name in $preload.Keys) {
        if ([string]::IsNullOrWhiteSpace([Environment]::GetEnvironmentVariable($name))) { Set-Item "env:$name" $preload[$name] }
    }
    # V2.7 opt-in (idea seen in a fork, own rule): VICTORY_LOAD_ALL_COMPUTE=1 with 24 GB of RAM or more makes every listed
    # compute pipeline at the start and keeps every compute pipeline (BOGDY_AMD_LOAD_ALL_COMPUTE=1, AMD only in the
    # engine). It changes what the drawn hold (8.5 GiB or less) and BOGDY_KEEP_COMPUTE leave to the world; on a bigger
    # card with these defaults that was so already. Run-time only: the cache identity does not change. A value you set wins.
    if ("$env:VICTORY_LOAD_ALL_COMPUTE" -match '^\s*(1|on|true|yes)\s*$') {
        if ($ramGb -ge 24) {
            if ([string]::IsNullOrWhiteSpace($env:BOGDY_AMD_LOAD_ALL_COMPUTE)) { $env:BOGDY_AMD_LOAD_ALL_COMPUTE = '1' }
            Write-Host "Compute pipelines: all made at the start and kept (VICTORY_LOAD_ALL_COMPUTE=1, RAM $ramGb GB; BOGDY_AMD_LOAD_ALL_COMPUTE=$env:BOGDY_AMD_LOAD_ALL_COMPUTE)."
        }
        else { Write-Host "Compute pipelines: VICTORY_LOAD_ALL_COMPUTE=1 asks for 24 GB of RAM or more (RAM $ramGb GB): left as they are." }
    }
    # V2.8 opt-in (A/B, not a default until measured): VICTORY_MIMALLOC_RELAXED=1 with 16 GB of RAM or more sets mimalloc's
    # purge delay back to v3's own 1000 ms and commits its pages up front (the engine's own defaults are 200 ms and on
    # demand, apps\bogdy\src\main.rs tune_allocator, for a low commit charge): fewer decommit/commit calls into the
    # kernel and fewer TLB shootdowns across 12 threads, for some 100-300 MB more commit. The engine reads these as
    # mimalloc's own environment variables, which win over its defaults. A value you set wins here too.
    if ("$env:VICTORY_MIMALLOC_RELAXED" -match '^\s*(1|on|true|yes)\s*$') {
        if ($ramGb -ge 16) {
            if ([string]::IsNullOrWhiteSpace($env:MIMALLOC_PURGE_DELAY)) { $env:MIMALLOC_PURGE_DELAY = '1000' }
            if ([string]::IsNullOrWhiteSpace($env:MIMALLOC_PAGE_COMMIT_ON_DEMAND)) { $env:MIMALLOC_PAGE_COMMIT_ON_DEMAND = '0' }
            Write-Host "Allocator: purge delay $env:MIMALLOC_PURGE_DELAY ms, commit on demand $env:MIMALLOC_PAGE_COMMIT_ON_DEMAND (VICTORY_MIMALLOC_RELAXED=1, RAM $ramGb GB)."
        }
        else { Write-Host "Allocator: VICTORY_MIMALLOC_RELAXED=1 asks for 16 GB of RAM or more (RAM $ramGb GB): left as it is." }
    }
    Write-Host "Preload: RAM $ramGb GB; kept drawn $(if ($env:BOGDY_KEEP_DRAWN_PIPELINES) { $env:BOGDY_KEEP_DRAWN_PIPELINES } else { 'engine default' }), no-depth $(if ($env:BOGDY_PRELOAD_NO_DEPTH) { $env:BOGDY_PRELOAD_NO_DEPTH } else { 'engine default' }), quad $(if ($env:BOGDY_KEEP_QUAD) { $env:BOGDY_KEEP_QUAD } else { 'engine default' })"
    # The launcher's "texture room %" is the card memory target as a share of the budget (the engine takes
    # 50-95). 80 is the untouched default of launchers up to 1.4.0, which always send it: target unchanged.
    if ($null -ne $TextureRoomPercent -and $TextureRoomPercent -ne 80) {
        $env:BOGDY_VRAM_TARGET_PCT = "$([Math]::Min([int]$TextureRoomPercent, 95))"
        Write-Host "Texture room: card memory target $env:BOGDY_VRAM_TARGET_PCT% of the budget"
        $targetRow = Get-BogdySavedSetting -Data $Data -Key 'vram_target'
        if ($targetRow -and $targetRow -ne 'default') { Write-Host "vram_target = $targetRow in settings.ini wins over the texture room." }
    }
    elseif ($null -ne $TextureRoomPercent) { Write-Host 'Texture room: 80 (launcher default), target unchanged' }
    Write-Host "Card: AMD; $logicalProcessors logical processors, sub-render workers $(if ($env:BOGDY_SUBRENDER_WORKERS) { $env:BOGDY_SUBRENDER_WORKERS } else { "the engine's" }), fed-heap queues $env:BOGDY_FEED_QUEUES, main-thread core $env:BOGDY_CORE_THREADS"
    # V2.7: what the scripts make of the adapter beyond its name (Get-BogdyCardClass); said only when there is something
    # to say. No value of a start depends on it: only a first install's settings tier does.
    $cardClass = Get-BogdyCardClass -Names $cardNames -DedicatedBytes $cardBytes
    if ($cardClass.Evidence) { Write-Host "Card class: $($cardClass.Evidence). No value of this start depends on it; a first install's settings tier does." }
    Write-Host "VRAM saving: $(if ($vramSaving) { "on (kept mips $env:BOGDY_KEPT_MIPS_MB MB, target $env:BOGDY_VRAM_TARGET_PCT%)" } else { 'off (VICTORY_VRAM_SAVING=0)' })"
    $vendor
}

# ---- V2.6 safety net after a GPU hang (PLAY_AMD.ps1 only, AMD only) ------------------------------------------------------
# RX 9060 XT 16 GB, driver 32.0.32031.5009: with BOGDY_COPY_SLAB_REUSE on, both starts with the player in a car hung the card
# (DXGI_ERROR_DEVICE_HUNG; DRED: a page fault in a recently freed heap), and none of the two without it (cause not proven).
# The reuse is what took the hitches away, so it is not dropped for good: a start that ends in a GPU hang (the detection
# that turns DRED on for the next start) with the reuse on makes the next 3 starts run with BOGDY_COPY_SLAB_REUSE=0, over
# any value the caller or the launcher set; then the normal value comes back by itself. A hang with the reuse off (one of
# those 3 starts too) is not laid on it: the count stays as it is. BOGDY_COPY_SLAB_REUSE is runtime-only (the prepared
# cache stays) and AMD-only in the engine; the net changes nothing on another card. The count lives beside the DRED
# marker: gpu-hang-slab-reuse-off.txt holds the starts left, then the start and the line of the hang.
# VICTORY_HANG_FALLBACK=0 (off/false/no) turns the net off: nothing read, written or changed (test runs).
$script:BogdySlabFallbackFile = 'gpu-hang-slab-reuse-off.txt'
$script:BogdySlabFallbackStarts = 3

function Test-BogdyHangFallbackOff {
    <#
    .SYNOPSIS
        Whether VICTORY_HANG_FALLBACK turns the safety net after a GPU hang off (0, off, false or no).
    #>
    [CmdletBinding()]
    [OutputType([bool])]
    param()
    "$env:VICTORY_HANG_FALLBACK" -match '^\s*(0|off|false|no)\s*$'
}

function Use-BogdySlabReuseFallback {
    <#
    .SYNOPSIS
        PLAY_AMD.ps1, after Set-BogdyEngineEnvironment: while the safety net has starts left, this start gets
        BOGDY_COPY_SLAB_REUSE=0 (over any value) and is counted at once; said in the console.
    .PARAMETER LogDirectory
        PLAY_AMD.ps1's logs folder (that of the DRED marker).
    .PARAMETER Vendor
        Set-BogdyEngineEnvironment's answer; only AMD takes the net.
    .OUTPUTS
        The line for this start's log when the net turned the reuse off; nothing otherwise.
    #>
    [CmdletBinding()]
    [OutputType([string])]
    param([Parameter(Mandatory)][string]$LogDirectory, [string]$Vendor)
    if ($Vendor -ne 'AMD' -or (Test-BogdyHangFallbackOff)) { return }
    $file = Join-Path $LogDirectory $script:BogdySlabFallbackFile
    if (!(Test-Path -LiteralPath $file -PathType Leaf)) { return }
    $lines = @(Get-Content -LiteralPath $file -ErrorAction SilentlyContinue)
    $first = if ($lines.Count) { "$($lines[0])".Trim() } else { '' }
    # A count that cannot be read still says that a hang was noted: one start without the reuse.
    $left = if ($first -match '^\d{1,6}$') { [Math]::Min([int]$first, $script:BogdySlabFallbackStarts) } else { 1 }
    $why = if ($lines.Count -gt 1) { "$($lines[1])".Trim() } else { '' }
    # Counted now: a start whose console is closed (which ends this script with it) counts too.
    try {
        if ($left -gt 1) { Set-Content -LiteralPath $file -Value @("$($left - 1)", $why) -Encoding utf8 -ErrorAction Stop }
        else { Remove-Item -LiteralPath $file -Force -ErrorAction Stop }
    } catch { Write-Host "Red de seguridad: no se pudo actualizar $file ($_)" }
    if ($left -le 0) { return }
    $env:BOGDY_COPY_SLAB_REUSE = '0'
    $from = if ($why) { " ($(($why -split ': ', 2)[0]))" } else { '' }
    $note = "Red de seguridad: partida $($script:BogdySlabFallbackStarts - $left + 1) de $($script:BogdySlabFallbackStarts) con BOGDY_COPY_SLAB_REUSE=0 (sin reutilizar rangos de copia) tras un cuelgue de la GPU con el reuso encendido$from."
    $next = if ($left -gt 1) { "quedan $($left - 1); despues vuelve sola a lo normal" } else { 'la siguiente partida vuelve sola a lo normal' }
    Write-Host "$note Puede haber mas tirones; $next (VICTORY_HANG_FALLBACK=0 quita la red)." -ForegroundColor Yellow
    $note
}

function Test-BogdySlabReuseOn {
    <#
    .SYNOPSIS
        Whether reused copy ranges were on in the start that wrote -Log: the engine's own line ("host copies: ...
        (BOGDY_COPY_SLAB_REUSE; ...) on=true" or "on=false", written when the reuse is on or asked for); without it, whether
        that start left them on on an AMD card (on by default there: any -Asked but 0, off, false or no, unset included).
    #>
    [CmdletBinding()]
    [OutputType([bool])]
    param([Parameter(Mandatory)][string]$Log, [string]$Asked, [string]$Vendor)
    $said = @(Select-String -LiteralPath $Log -Pattern 'BOGDY_COPY_SLAB_REUSE.*?\son=(true|false)\b' -CaseSensitive -List -ErrorAction SilentlyContinue)
    if ($said.Count) { return $said[0].Matches[0].Groups[1].Value -ceq 'true' }
    $Vendor -eq 'AMD' -and "$Asked" -notmatch '^\s*(0|off|false|no)\s*$'
}

function Register-BogdySlabReuseHang {
    <#
    .SYNOPSIS
        PLAY_AMD.ps1, after a start that ended in a GPU hang: when reused copy ranges were on and the net had not turned them
        off, the next 3 starts run without them; otherwise the hang is not laid on them and the count stays. Said in the
        console and at the end of the start's log.
    .PARAMETER ForcedOff
        This start was one of the net's own (Use-BogdySlabReuseFallback turned the reuse off).
    .PARAMETER Asked
        BOGDY_COPY_SLAB_REUSE as this start had it.
    .PARAMETER Hang
        The log line of the hang.
    #>
    [CmdletBinding()]
    [OutputType([void])]
    param([Parameter(Mandatory)][string]$LogDirectory, [Parameter(Mandatory)][string]$Log, [string]$Vendor, [bool]$ForcedOff,
        [string]$Asked, [string]$Hang)
    if ($Vendor -ne 'AMD' -or (Test-BogdyHangFallbackOff)) { return }
    if (!$ForcedOff -and (Test-BogdySlabReuseOn -Log $Log -Asked $Asked -Vendor $Vendor)) {
        $why = "$(Split-Path -Leaf $Log): $("$Hang".Trim())"
        if ($why.Length -gt 400) { $why = $why.Substring(0, 400) }
        Set-Content -LiteralPath (Join-Path $LogDirectory $script:BogdySlabFallbackFile) -Value @("$($script:BogdySlabFallbackStarts)", $why) -Encoding utf8
        $say = "Red de seguridad: cuelgue de la GPU con BOGDY_COPY_SLAB_REUSE encendido: las $($script:BogdySlabFallbackStarts) proximas partidas arrancan con BOGDY_COPY_SLAB_REUSE=0 y despues vuelve solo a lo normal (VICTORY_HANG_FALLBACK=0 quita la red)."
    }
    else {
        $by = if ($ForcedOff) { ' por la propia red' } else { '' }
        $say = "Red de seguridad: este cuelgue de la GPU fue con BOGDY_COPY_SLAB_REUSE apagado${by}: no se culpa al reuso de rangos de copia y la red no cambia."
    }
    Write-Host $say -ForegroundColor Yellow
    Add-BogdyLogNote -Log $Log -Text $say
}

function Add-BogdyLogNote {
    <#
    .SYNOPSIS
        A line of PLAY_AMD.ps1 at the end of a start's log, once the engine is gone (it writes the log over at the start),
        stamped as the engine's lines are. Never stops the script.
    #>
    [CmdletBinding()]
    [OutputType([void])]
    param([Parameter(Mandatory)][string]$Log, [Parameter(Mandatory)][string]$Text)
    if (!(Test-Path -LiteralPath $Log -PathType Leaf)) { return }
    $stamp = [DateTime]::UtcNow.ToString("yyyy-MM-dd'T'HH:mm:ss.ffffff'Z'", [Globalization.CultureInfo]::InvariantCulture)
    try { [IO.File]::AppendAllText($Log, "$stamp  WARN PLAY_AMD.ps1: $Text`n") } catch { }
}
