# SPDX-License-Identifier: GPL-3.0-or-later
# Owned optional helper: local Discord IPC only; no account credentials or raw replies logged.
param(
    [int]$RuntimePid = 0,
    [string]$ApplicationId = '',
    [string]$ImageKey = 'logo',
    [string]$PlayUrl = '',
    [string]$DiscordUrl = '',
    [string]$PipePrefix = 'discord-ipc-',
    [ValidateRange(1,10)][int]$PipeCount = 10,
    [string]$StatusFile,
    [ValidateRange(0,60)][int]$StopAfterSeconds = 0,
    [switch]$ProbeOnly,
    [switch]$LoadOnly
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$script:RuntimePid=$RuntimePid
$script:ApplicationId=$ApplicationId
$script:ImageKey=$ImageKey
$script:PlayUrl=$PlayUrl
$script:DiscordUrl=$DiscordUrl
$script:StopAfterSeconds=$StopAfterSeconds
$script:ProbeOnly=$ProbeOnly
$script:acknowledgedEver=$false
$script:artworkAcknowledged=$false


$script:watchPresence = $false
$script:presenceLanguage = [Globalization.CultureInfo]::CurrentUICulture.TwoLetterISOLanguageName
$script:presenceSignal = $null
$script:allowPresenceSignal = $false
function Start-PresenceSignal {
    if (-not $script:allowPresenceSignal -or $null -ne $script:presenceSignal) { return }
    try {
        $name = "Local\SUSPECT_PresenceReady_$($script:RuntimePid)"
        $script:presenceSignal = [Threading.EventWaitHandle]::new(
            $false, [Threading.EventResetMode]::ManualReset, $name
        )
        [void]$script:presenceSignal.Set()
    } catch {
        Stop-PresenceSignal
    }
}
function Stop-PresenceSignal {
    $eventHandle = $script:presenceSignal
    $script:presenceSignal = $null
    if ($null -eq $eventHandle) { return }
    try { [void]$eventHandle.Reset() } catch {}
    try { $eventHandle.Dispose() } catch {}
}

function Read-PresenceMap {
    $map = $view = $null
    try {
        $map = [IO.MemoryMappedFiles.MemoryMappedFile]::OpenExisting(('Local\SUSPECT_Presence_' + $script:RuntimePid), [IO.MemoryMappedFiles.MemoryMappedFileRights]::Read)
        $view = $map.CreateViewAccessor(0, 256, [IO.MemoryMappedFiles.MemoryMappedFileAccess]::Read)
        $generation = $view.ReadUInt32(0)
        if (!$generation -or ($generation -band 1)) { return }
        [Threading.Thread]::MemoryBarrier()
        $data = [byte[]]::new(256)
        for ($i = 0; $i -lt 84; $i++) { $data[$i] = $view.ReadByte($i) }
        [Threading.Thread]::MemoryBarrier()
        if ($view.ReadUInt32(0) -ne $generation -or [BitConverter]::ToUInt32($data,0) -ne $generation) { return }
        $age = [Environment]::TickCount64 - [BitConverter]::ToInt64($data,8)
        if ($age -lt 0 -or $age -gt 20000) { return }
        $end = [Array]::IndexOf($data,[byte]0,20,64)
        $zone = ''
        if ($end -gt 20) {
            $candidate = [Text.Encoding]::ASCII.GetString($data,20,($end-20))
            if ($candidate -cmatch '\A[A-Za-z0-9 ._-]+\z') { $zone = $candidate.Trim() }
        }
        return [pscustomobject]@{ Wanted=$data[16]; Mode=$data[17]; Actor=$data[18]; Zone=$zone }
    } catch { return } finally {
        if ($null -ne $view) { $view.Dispose() }
        if ($null -ne $map) { $map.Dispose() }
    }
}

function Get-PresenceText {
    $words = @{
        es=@('Jugando a','A pie','Conduciendo','De pasajero')
        en=@('Playing','On foot','Driving','Passenger')
        fr=@('Joue à','À pied','Au volant','Passager')
        pt=@('Jogando','A pé','Dirigindo','Passageiro')
        de=@('Spielt','Zu Fuß','Am Steuer','Beifahrer')
        it=@('Gioca a','A piedi','Alla guida','Passeggero')
        ru=@('Играет в','Пешком','За рулём','Пассажир')
        pl=@('Gra w','Pieszo','Za kierownicą','Pasażer')
        tr=@('Oynuyor','Yaya','Direksiyonda','Yolcu')
        zh=@('正在玩','步行','驾驶','乘客')
        ja=@('プレイ中','徒歩','運転中','同乗中')
        ko=@('플레이 중','도보','운전 중','동승 중')
    }
    $w = $words[$script:presenceLanguage]
    if (!$w) { $w = $words.en }
    $m = Read-PresenceMap
    $details = $w[0] + ' VIctory Suspect'
    $state = 'VIctory Suspect 1.2.0'
    if ($null -ne $m) {
        $movement = @()
        if ($m.Actor -in 1,2,3) { $movement += @('','Jason','Lucia','Mandy')[$m.Actor] }
        if ($m.Mode -in 1,2,3) { $movement += $w[$m.Mode] }
        if ($movement.Count) { $details = $movement -join ' · ' }
        $city = @()
        if ($m.Zone) { $city += $m.Zone }
        if ($m.Wanted -ge 1 -and $m.Wanted -le 5) { $city += ('★' * $m.Wanted) }
        if ($city.Count) { $state = $city -join ' · ' }
    }
    return @{ details=$details; state=$state }
}

function Update-PresenceIfChanged($Pipe) {
    if (!$script:watchPresence -or $script:clock.ElapsedMilliseconds -lt $script:nextPresence) { return }
    $script:nextPresence = $script:clock.ElapsedMilliseconds + 15000
    $new = Get-PresenceText
    if ($new.details -ceq $script:presenceText.details -and $new.state -ceq $script:presenceText.state) { return }
    $script:presenceText = $new
    $script:presenceNonce = [Guid]::NewGuid().ToString('N')
    Send-PresenceActivity $Pipe $script:presenceArt $script:presenceNonce $script:presenceButton
}

function Get-PresenceField($Object, [string]$Name) {
    if ($null -eq $Object) { return $null }
    $property = $Object.PSObject.Properties[$Name]
    if ($null -ne $property) { return $property.Value }
    return $null
}
function Test-PresenceLifetime {
    $script:runtime.Refresh()
    return (!$script:runtime.HasExited -and
        ($script:StopAfterSeconds -eq 0 -or $script:clock.Elapsed.TotalSeconds -lt $script:StopAfterSeconds))
}
function Set-PresenceStatus([string]$Phase, [bool]$Artwork = $false) {
    # Deliberately exclude Discord READY/user data, packet contents and credentials.
    if($Phase -eq 'Acknowledged'){$script:acknowledgedEver=$true;$script:artworkAcknowledged=$Artwork}
    $state = [ordered]@{ApplicationId=$script:ApplicationId;Phase=$Phase;Artwork=$Artwork;AcknowledgedEver=$script:acknowledgedEver;ArtworkRequestedOnAck=$script:artworkAcknowledged;Utc=[DateTime]::UtcNow.ToString('o')}
    try {
        $directory = Split-Path $script:StatusFile -Parent
        $null = [IO.Directory]::CreateDirectory($directory)
        $temporary = $script:StatusFile + '.tmp'
        [IO.File]::WriteAllText($temporary,($state | ConvertTo-Json),[Text.UTF8Encoding]::new($false))
        [IO.File]::Move($temporary,$script:StatusFile,$true)
    } catch { } # Presence diagnostics must never stop the game or helper cleanup.
}
function Send-PresenceFrame($Pipe, [uint32]$Opcode, [byte[]]$Payload, [int]$TimeoutMs = 1000) {
    if ($Payload.Length -gt 65536) { throw 'FrameTooLarge' }
    $bytes = [byte[]]::new(8 + $Payload.Length)
    [BitConverter]::GetBytes($Opcode).CopyTo($bytes,0)
    [BitConverter]::GetBytes([uint32]$Payload.Length).CopyTo($bytes,4)
    $Payload.CopyTo($bytes,8)
    $write = $Pipe.WriteAsync($bytes,0,$bytes.Length)
    if (!$write.Wait($TimeoutMs)) { throw 'WriteTimeout' }
    $write.GetAwaiter().GetResult()
}
function Receive-PresenceBytes($Pipe, [int]$Length, [long]$DeadlineMs) {
    $bytes = [byte[]]::new($Length)
    $offset = 0
    while ($offset -lt $Length) {
        $read = $Pipe.ReadAsync($bytes,$offset,$Length-$offset)
        while (!$read.Wait(100)) {
            if (!(Test-PresenceLifetime)) { return $null }
            if ($DeadlineMs -eq [long]::MaxValue) { Update-PresenceIfChanged $Pipe }
            if ($script:clock.ElapsedMilliseconds -ge $DeadlineMs) { throw 'ReadTimeout' }
        }
        $count = $read.GetAwaiter().GetResult()
        if ($count -eq 0) { throw 'Disconnected' }
        $offset += $count
    }
    return ,$bytes
}
function Receive-PresenceFrame($Pipe, [int]$TimeoutMs = 0) {
    $deadline = if ($TimeoutMs -gt 0) { $script:clock.ElapsedMilliseconds+$TimeoutMs } else { [long]::MaxValue }
    $header = Receive-PresenceBytes $Pipe 8 $deadline
    if ($null -eq $header) { return $null }
    $opcode = [BitConverter]::ToUInt32($header,0)
    $length = [BitConverter]::ToUInt32($header,4)
    if ($length -gt 65536 -or $opcode -gt 4) { throw 'InvalidFrame' }
    $payload = Receive-PresenceBytes $Pipe ([int]$length) $deadline
    if ($null -eq $payload) { return $null }
    return [pscustomobject]@{Opcode=$opcode;Payload=$payload}
}
function Send-PresenceJson($Pipe, [uint32]$Opcode, $Value) {
    $payload = [Text.Encoding]::UTF8.GetBytes(($Value | ConvertTo-Json -Depth 12 -Compress))
    Send-PresenceFrame $Pipe $Opcode $payload
}
function Read-PresenceJson($Frame) {
    return ([Text.UTF8Encoding]::new($false,$true)).GetString($Frame.Payload) | ConvertFrom-Json -Depth 32
}
function New-PresenceActivity([bool]$Artwork, [bool]$Button = $true) {
    $text = if ($script:watchPresence) { $script:presenceText } else { Get-PresenceText }
    $activity = [ordered]@{
        type=0
        details = $text.details
        state = $text.state
        timestamps=@{start=$script:started}
        instance=$false
    }
    if ($Artwork -and $script:ImageKey) {
        $activity.assets=@{large_image=$script:ImageKey;large_text='VIctory Suspect'}
    }
    # Shown to others who look at the profile, not to the player.
    if ($Button -and $script:PlayUrl) {
        $activity.buttons=@(@{label='VIctory Suspect';url=$script:PlayUrl})
    }
    return $activity
}
function Send-PresenceActivity($Pipe, [bool]$Artwork, [string]$Nonce, [bool]$Button = $true) {
    Send-PresenceJson $Pipe 1 @{cmd='SET_ACTIVITY';args=@{pid=$script:RuntimePid;activity=(New-PresenceActivity $Artwork $Button)};nonce=$Nonce}
}
function Invoke-PresenceSession($Pipe) {
    Send-PresenceJson $Pipe 0 @{v=1;client_id=$script:ApplicationId}
    $frame = Receive-PresenceFrame $Pipe 3000
    if ($null -eq $frame -or $frame.Opcode -ne 1) { return }
    $ready = Read-PresenceJson $frame
    if ((Get-PresenceField $ready 'evt') -ne 'READY') { throw 'HandshakeRejected' }
    Set-PresenceStatus 'Ready'
    if ($script:ProbeOnly) { return }
    $nonce = [Guid]::NewGuid().ToString('N')
    $artwork = ![string]::IsNullOrEmpty($script:ImageKey)
    $button = $true
    $script:presenceText = Get-PresenceText
    $script:presenceArt = $artwork
    $script:presenceButton = $button
    $script:presenceNonce = $nonce
    $script:nextPresence = $script:clock.ElapsedMilliseconds + 15000
    $script:watchPresence = $true
    Send-PresenceActivity $Pipe $artwork $nonce
    $acknowledged = $false
    try {
        while (Test-PresenceLifetime) {
            if ($acknowledged) { Update-PresenceIfChanged $Pipe }
            $frame = Receive-PresenceFrame $Pipe $(if($acknowledged){0}else{3000})
            if ($null -eq $frame) { break }
            if ($frame.Opcode -eq 3) {
                Send-PresenceFrame $Pipe 4 $frame.Payload # PING -> PONG; do not parse/store it.
                continue
            }
            if ($frame.Opcode -ne 1) { break }
            $response = Read-PresenceJson $frame
            if ((Get-PresenceField $response 'nonce') -ne $script:presenceNonce) { continue }
            if ((Get-PresenceField $response 'evt') -eq 'ERROR') {
                if (!$artwork -and !$button) { throw 'ActivityRejected' }
                # An unavailable asset, then refused buttons, must not prevent text-only presence.
                if ($artwork) { $artwork=$false } else { $button=$false }
                $nonce=[Guid]::NewGuid().ToString('N')
                $script:presenceNonce = $nonce
                $script:presenceArt = $false
                $script:presenceButton = $button
                Send-PresenceActivity $Pipe $false $nonce $button
                continue
            }
            if ((Get-PresenceField $response 'cmd') -eq 'SET_ACTIVITY') {
                $acknowledged=$true
                Start-PresenceSignal
                Set-PresenceStatus 'Acknowledged' $artwork
            }
        }
    } finally {
        Stop-PresenceSignal
        $script:watchPresence = $false
        try {
            # Clear only this title process's activity; disconnect also clears RPC presence.
            Send-PresenceJson $Pipe 1 @{cmd='SET_ACTIVITY';args=@{pid=$script:RuntimePid;activity=$null};nonce='clear'}
        } catch { }
    }
}

if ($LoadOnly) { return }
if ($RuntimePid -le 0 -or $ApplicationId -notmatch '^[1-9][0-9]{16,19}$') { exit 0 }
try {
    $script:runtime=[Diagnostics.Process]::GetProcessById($RuntimePid)
    $null=$script:runtime.Handle # Pin this process identity; do not attach to a reused PID.
} catch { exit 0 }
if (!$StatusFile) {
    $StatusFile=Join-Path $env:LOCALAPPDATA "VIctorySuspect/presence/status-$RuntimePid.json"
}
$script:StatusFile=$StatusFile
$script:allowPresenceSignal = -not $ProbeOnly
$script:clock=[Diagnostics.Stopwatch]::StartNew()
$script:started=[DateTimeOffset]::UtcNow.ToUnixTimeSeconds()
try {
    while (Test-PresenceLifetime) {
        $pipe=$null
        try {
            $script:watchPresence = $false
            for($index=0;$index -lt $PipeCount -and !$pipe;$index++) {
                $options=[IO.Pipes.PipeOptions]::Asynchronous -bor [IO.Pipes.PipeOptions]::CurrentUserOnly
                $candidate=[IO.Pipes.NamedPipeClientStream]::new('.',$PipePrefix+$index,[IO.Pipes.PipeDirection]::InOut,$options)
                try { $candidate.Connect(25);$pipe=$candidate } catch { $candidate.Dispose() }
            }
            if ($pipe) { Invoke-PresenceSession $pipe } else { Set-PresenceStatus 'Unavailable' }
        } catch { Set-PresenceStatus 'Disconnected' } finally { if($pipe){$pipe.Dispose()} }
        if ($ProbeOnly) { break }
        $retry=$script:clock.ElapsedMilliseconds+10000
        while ((Test-PresenceLifetime) -and $script:clock.ElapsedMilliseconds -lt $retry) { Start-Sleep -Milliseconds 200 }
    }
} finally {
    Stop-PresenceSignal
    if (!$ProbeOnly) { Set-PresenceStatus 'Stopped' }
    $script:runtime.Dispose()
}
