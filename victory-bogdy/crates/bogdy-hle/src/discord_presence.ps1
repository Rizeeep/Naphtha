# SPDX-License-Identifier: GPL-3.0-or-later
# Owned optional helper: local Discord IPC only; no account credentials or raw replies logged.
param(
    [int]$RuntimePid = 0,
    [string]$ApplicationId = '1576336210010312704',
    [string]$ImageKey = 'logo',
    [string]$PlayUrl = 'https://git.victorybogdy.com/victory-bogdy/victory-bogdy',
    [string]$DiscordUrl = 'https://discord.gg/Q2qbVBvW9c',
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
    $activity = [ordered]@{
        type=0
        details='JUGANDO EN PC - BY BOGDY 6 PC EDITION'
        state='VIctory Bogdy 3.1.1 Deluxe'
        timestamps=@{start=$script:started}
        instance=$false
    }
    if ($Artwork -and $script:ImageKey) {
        $activity.assets=@{large_image=$script:ImageKey;large_text='BY BOGDY 6 PC EDITION'}
    }
    # Shown to others who look at the profile, not to the player.
    if ($Button) {
        $activity.buttons=@(@{label='PLAY';url=$script:PlayUrl},@{label='DISCORD';url=$script:DiscordUrl})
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
    Send-PresenceActivity $Pipe $artwork $nonce
    $acknowledged = $false
    try {
        while (Test-PresenceLifetime) {
            $frame = Receive-PresenceFrame $Pipe $(if($acknowledged){0}else{3000})
            if ($null -eq $frame) { break }
            if ($frame.Opcode -eq 3) {
                Send-PresenceFrame $Pipe 4 $frame.Payload # PING -> PONG; do not parse/store it.
                continue
            }
            if ($frame.Opcode -ne 1) { break }
            $response = Read-PresenceJson $frame
            if ((Get-PresenceField $response 'nonce') -ne $nonce) { continue }
            if ((Get-PresenceField $response 'evt') -eq 'ERROR') {
                if (!$artwork -and !$button) { throw 'ActivityRejected' }
                # An unavailable asset, then refused buttons, must not prevent text-only presence.
                if ($artwork) { $artwork=$false } else { $button=$false }
                $nonce=[Guid]::NewGuid().ToString('N')
                Send-PresenceActivity $Pipe $false $nonce $button
                continue
            }
            if ((Get-PresenceField $response 'cmd') -eq 'SET_ACTIVITY') {
                $acknowledged=$true
                Set-PresenceStatus 'Acknowledged' $artwork
            }
        }
    } finally {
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
    $StatusFile=Join-Path $env:LOCALAPPDATA "VIctoryBogdy/presence/status-$RuntimePid.json"
}
$script:StatusFile=$StatusFile
$script:clock=[Diagnostics.Stopwatch]::StartNew()
$script:started=[DateTimeOffset]::UtcNow.ToUnixTimeSeconds()
try {
    while (Test-PresenceLifetime) {
        $pipe=$null
        try {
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
    if (!$ProbeOnly) { Set-PresenceStatus 'Stopped' }
    $script:runtime.Dispose()
}
