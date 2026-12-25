[CmdletBinding()]
# VIctory Bogdy V2.7: checks, before the game starts, the files and Windows features the program needs and
# fetches the ones that can be fetched safely. Used by PLAY_AMD.ps1 / PREPARE_AMD.ps1 (and START_PACKAGE.cmd).
#
# What is fetched (only when the file is missing or is not the pinned one - a right file already in the ZIP is never
# downloaded - and only if the SHA-256 is the pinned one - the same pins as the launcher's providers.rs and
# scripts\PACKAGE_AMD.ps1; nothing is installed system-wide, files go beside victory-amd.exe):
#   fsr\amd_fidelityfx_*_dx12.dll   AMD FidelityFX SDK 2.4.0 signed binaries (release attachment deps-v1 of the project's repository, git.victorybogdy.com; GTAHub copy as a fallback)
#   D3D12\D3D12Core.dll             Microsoft DirectX Agility SDK 1.620.2 (NuGet package, then the file)
#   SDL3.dll                        SDL 3.4.22 official DLL (same release attachment deps-v1)
# What is only reported (needs the player: admin rights / their own choice): Visual C++ Redistributable
# x64, Windows older than 10 2004 (build 19041), a GPU that is not AMD Radeon / NVIDIA, game folder.
# NVIDIA DLSS files are never fetched here (the launcher downloads them from NVIDIA).
#
# V2.7: a file that is there but is not the pinned one is no longer used as it is. It is fetched again and replaced
# (the file it replaces is kept beside it as <name>.old); if that cannot be done the script stops with exit code 1.
# VICTORY_DEPS_ALLOW_MISMATCH=1 (or -AllowMismatch) is for whoever uses another version on purpose: the file is kept and
# used, a warning with both hashes is printed and a line is added to deps-mismatch.log beside victory-amd.exe.
#
# Exit code: 0 = everything needed is there; 1 = something required is still missing or wrong (message printed).
# Switch off the downloads with -NoDownload or VICTORY_NO_AUTO_DEPS=1 (offline PCs): it then only reports.
param(
    # Folder of victory-amd.exe (default: the parent of this script's folder).
    [string]$Root,
    [switch]$NoDownload,
    [ValidateSet('auto', 'es', 'en')][string]$Language = 'auto',
    # Only check the files (no Windows/GPU lines): for scripts that print their own header.
    [switch]$FilesOnly,
    # Keep and use a file that is not the pinned one (the same as VICTORY_DEPS_ALLOW_MISMATCH=1).
    [switch]$AllowMismatch,
    # Run the checks of this script's own logic with simulated local files (no network) and exit: 0 = all pass.
    [switch]$SelfTest,
    # Define the table and the functions and return (for a script that dot-sources this one).
    [switch]$DefineOnly
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

# ---------------------------------------------------------------------------------------------------------------------
# The dependency table: every URL and every SHA-256 this script uses is here and nowhere else.
# Pinned (checked 2026-12-11; identical to the launcher's providers.rs and PACKAGE_AMD.ps1).
# ---------------------------------------------------------------------------------------------------------------------
# Source 'release': the unmodified file, attached with a stable name (Name) to the release deps-v1. The project's own
# site first, the historical GTAHub copy (same files, same pins) as a fallback.
$depMirrors = @(
    'https://git.victorybogdy.com/victory-bogdy/victory-bogdy/releases/download/deps-v1',
    'https://git.gtahub.st/ByBogdy/victory-bogdy/releases/download/deps-v1'
)
# Source 'package': the file is the entry Entry of the ZIP at Url (PackageSha256 pins the whole ZIP).
# Source 'none': never fetched here (Required = $false: only said, never an error).
$depTable = @(
    # Microsoft DirectX Agility SDK 1.620.2. It is the only file taken from a host that is not the project's. To serve it
    # from the project's release instead: attach the unmodified D3D12Core.dll (same SHA-256) to the release deps-v1 of
    # both sites as 'D3D12Core.dll', then replace the next line with the commented one below it (nothing else changes).
    [pscustomobject]@{ Rel = 'D3D12\D3D12Core.dll'; Sha256 = '70a6d47d335b4a15180544c01a35b84474522a369dc582d85fe057313a3aeaa0'; Required = $true; Source = 'package'; Url = 'https://www.nuget.org/api/v2/package/Microsoft.Direct3D.D3D12/1.620.2'; PackageSha256 = '70489669c2bbeaf318b62d72b0ac3e753d521387bfc848c9763791c4e920bfcc'; Entry = 'build/native/bin/x64/D3D12Core.dll' }
    # [pscustomobject]@{ Rel = 'D3D12\D3D12Core.dll'; Sha256 = '70a6d47d335b4a15180544c01a35b84474522a369dc582d85fe057313a3aeaa0'; Required = $true; Source = 'release'; Name = 'D3D12Core.dll' }
    # AMD FidelityFX SDK 2.4.0 (signed binaries) and SDL 3.4.22.
    [pscustomobject]@{ Rel = 'fsr\amd_fidelityfx_loader_dx12.dll'; Sha256 = 'e2191d3c0828be45eb8affd4e3ec0378f2293adc345b772a7170edcf3b021ecb'; Required = $true; Source = 'release'; Name = 'amd_fidelityfx_loader_dx12.dll' }
    [pscustomobject]@{ Rel = 'fsr\amd_fidelityfx_upscaler_dx12.dll'; Sha256 = 'aad4fccccb29084a655f9a4f9f613bd22c8c03fb4a0f8840148cc6543b4ccace'; Required = $true; Source = 'release'; Name = 'amd_fidelityfx_upscaler_dx12.dll' }
    [pscustomobject]@{ Rel = 'fsr\amd_fidelityfx_framegeneration_dx12.dll'; Sha256 = 'e6843252f58b0341a0d80f6a20bc0d840643ee95bc48c22cac08745344577bb6'; Required = $true; Source = 'release'; Name = 'amd_fidelityfx_framegeneration_dx12.dll' }
    [pscustomobject]@{ Rel = 'SDL3.dll'; Sha256 = '6cffcf8abea2d0368ac7685e1e9bdf02a4f8d02bc33f623801f5898de70c9aa1'; Required = $true; Source = 'release'; Name = 'SDL3.dll' }
    # Intel XeSS (libxess 2.0.2.68, libxess_fg 1.3.1.78, libxell 1.3.2.10). Only needed when XeSS is chosen (AMD cards use
    # FSR by default): never fetched here (the launcher takes them from Intel's archive) and never an error.
    [pscustomobject]@{ Rel = 'xess\libxess.dll'; Sha256 = '251659dd84a3e84de67c886a4186e01f3eca49b00641906fe38bb6b807e5d5b7'; Required = $false; Source = 'none' }
    [pscustomobject]@{ Rel = 'xess\libxess_fg.dll'; Sha256 = 'ec5e0c65e075570c6ede72618bb666d0be0c2e10b2ea9762c0fe8cb8e375ab27'; Required = $false; Source = 'none' }
    [pscustomobject]@{ Rel = 'xess\libxell.dll'; Sha256 = 'd2030dcd694fda8f2ec7e044b13e6db8f0b56d4ba9113a5efad334e3f3ded8c7'; Required = $false; Source = 'none' }
)
# The oldest Visual C++ runtime the program and the FSR DLLs were linked with (14.44; read from their PE headers).
$vcMinimum = [version]'14.44'
# ---------------------------------------------------------------------------------------------------------------------

if ([string]::IsNullOrWhiteSpace($Root)) { $Root = Split-Path $PSScriptRoot -Parent }
if ($env:VICTORY_NO_AUTO_DEPS -eq '1') { $NoDownload = $true }
if ($env:VICTORY_DEPS_ALLOW_MISMATCH -eq '1') { $AllowMismatch = $true }
if ($Language -eq 'auto') { $Language = if ((Get-Culture).TwoLetterISOLanguageName -eq 'es') { 'es' } else { 'en' } }
function T([string]$es, [string]$en) { if ($Language -eq 'es') { $es } else { $en } }

function Get-Sha256([string]$Path) { (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant() }
function Get-BytesSha256([byte[]]$Bytes) { [BitConverter]::ToString([Security.Cryptography.SHA256]::HashData($Bytes)).Replace('-', '').ToLowerInvariant() }
function Test-Present([string]$Path) { (Test-Path -LiteralPath $Path -PathType Leaf) -and ((Get-Item -LiteralPath $Path).Length -gt 0) }

# Writes $Bytes to $Target only if they are the pinned ones. A file already there is kept as $Target.old and replaced
# only after the new one is whole on the disk.
function Save-Verified([string]$Target, [byte[]]$Bytes, [string]$Sha) {
    $got = Get-BytesSha256 $Bytes
    if ($got -ne $Sha) { throw (T "la descarga no coincide con el SHA-256 esperado ($got)" "the download does not match the expected SHA-256 ($got)") }
    New-Item -ItemType Directory -Force (Split-Path -Parent $Target) | Out-Null
    $part = "$Target.$PID.part"
    try {
        [IO.File]::WriteAllBytes($part, $Bytes)
        $kept = Test-Path -LiteralPath $Target -PathType Leaf
        if ($kept) { Move-Item -LiteralPath $Target -Destination "$Target.old" -Force }
        try { Move-Item -LiteralPath $part -Destination $Target -Force }
        catch {
            # Nothing is left half done: the file that was there goes back.
            if ($kept -and -not (Test-Path -LiteralPath $Target)) { Move-Item -LiteralPath "$Target.old" -Destination $Target -Force }
            throw
        }
    } finally { Remove-Item -LiteralPath $part -Force -ErrorAction SilentlyContinue }
}
function Get-Bytes([string]$Url, [string]$ExpectedPackageSha) {
    if ($Url -notlike 'https://*') { throw 'only https downloads' }
    $tmp = Join-Path ([IO.Path]::GetTempPath()) ("victory-dep-$PID-" + [guid]::NewGuid().ToString('N'))
    try {
        Invoke-WebRequest -Uri $Url -OutFile $tmp -UseBasicParsing -TimeoutSec 180 -MaximumRedirection 5
        if ((Get-Item -LiteralPath $tmp).Length -gt 128MB) { throw 'download too large' }
        if ($ExpectedPackageSha -and (Get-Sha256 $tmp) -ne $ExpectedPackageSha) { throw (T 'el paquete oficial no es el esperado' 'the official package is not the expected one') }
        return , [IO.File]::ReadAllBytes($tmp)
    } finally { Remove-Item -LiteralPath $tmp -Force -ErrorAction SilentlyContinue }
}
function Get-ZipEntryBytes([byte[]]$Zip, [string]$Entry) {
    Add-Type -AssemblyName System.IO.Compression
    $ms = [IO.MemoryStream]::new($Zip)
    $archive = [IO.Compression.ZipArchive]::new($ms)
    try {
        $e = $archive.GetEntry($Entry)
        if (-not $e) { throw "$Entry not in the package" }
        if ($e.Length -gt 64MB) { throw 'entry too large' }
        $out = [IO.MemoryStream]::new()
        $s = $e.Open(); try { $s.CopyTo($out) } finally { $s.Dispose() }
        return , $out.ToArray()
    } finally { $archive.Dispose(); $ms.Dispose() }
}

# The bytes of a table entry from where the table says (the only function that goes to the network). They are verified
# against the pin here (the whole attachment, or the whole package) and again in Save-Verified before they are written.
function Get-DepBytes([object]$Dep) {
    switch ($Dep.Source) {
        'release' {
            $last = $null
            foreach ($b in $depMirrors) {
                try { return , (Get-Bytes "$b/$($Dep.Name)" $Dep.Sha256) } catch { $last = $_ }
            }
            throw $last
        }
        'package' { return , (Get-ZipEntryBytes (Get-Bytes $Dep.Url $Dep.PackageSha256) $Dep.Entry) }
        default { throw "$($Dep.Rel) is not fetched by this script" }
    }
}

# Decides what to do with one pinned file and does it. No network of its own: -Fetch (a script block that returns the
# file's bytes, or throws) is the only way a file is obtained; without it nothing is fetched (downloads off, or a file
# this script does not fetch). Returns Status and, when the file is there, its SHA-256 (Actual):
#   ok                the file is the pinned one (nothing fetched)
#   fetched           it was missing (or empty) and is now the pinned one
#   repaired          it was another file and is now the pinned one (the other one is kept as <name>.old)
#   mismatch-allowed  it is another file and -AllowMismatch keeps it (nothing fetched)
#   missing           it is missing and could not be fetched (Error says why)
#   mismatch          it is another file and could not be replaced (Error says why); the file is left as it was
function Resolve-Dep {
    param(
        [Parameter(Mandatory)][string]$Rel,
        [Parameter(Mandatory)][string]$Path,
        [Parameter(Mandatory)][string]$Sha256,
        [scriptblock]$Fetch,
        [switch]$AllowMismatch
    )
    $present = Test-Present $Path
    $actual = if ($present) { Get-Sha256 $Path } else { $null }
    $result = { param($status, $why) [pscustomobject]@{ Rel = $Rel; Status = $status; Actual = $actual; Expected = $Sha256; Error = $why } }
    if ($present -and $actual -eq $Sha256) { return (& $result 'ok' $null) }
    if ($present -and $AllowMismatch) { return (& $result 'mismatch-allowed' $null) }
    $failed = if ($present) { 'mismatch' } else { 'missing' }
    if (-not $Fetch) { return (& $result $failed $null) }
    if ($present) { Write-Host (T "${Rel} no es el archivo fijado de esta version (SHA-256 $actual): descargando el correcto y comprobando su SHA-256..." "${Rel} is not this version's pinned file (SHA-256 $actual): downloading the right one and checking its SHA-256...") }
    else { Write-Host (T "Falta ${Rel}: descargando y comprobando su SHA-256..." "${Rel} is missing: downloading it and checking its SHA-256...") }
    try {
        Save-Verified $Path (& $Fetch) $Sha256
    } catch { return (& $result $failed $_.Exception.Message) }
    if ($present) {
        Write-Warning (Get-DepReplacedNotice $Rel $Path $actual)
        return (& $result 'repaired' $null)
    }
    Write-Host (T "  $Rel instalado." "  $Rel installed.")
    return (& $result 'fetched' $null)
}

# How to keep a file that is not the pinned one, said the same way wherever it is offered (ES / EN).
function Get-AllowMismatchHint {
    T 'Si usas otra version a proposito: abre una consola (cmd o PowerShell), ejecuta  setx VICTORY_DEPS_ALLOW_MISMATCH 1  , cierra el launcher y esa consola y vuelve a abrir (setx solo vale para lo que se abre despues); o arranca este script con el parametro -AllowMismatch.' 'If you use another version on purpose: open a console (cmd or PowerShell), run  setx VICTORY_DEPS_ALLOW_MISMATCH 1  , close the launcher and that console and open this again (setx only reaches what is opened afterwards); or start this script with the -AllowMismatch parameter.'
}

# What is said on the screen when a file that was there has been replaced by the pinned one (ES / EN).
function Get-DepReplacedNotice([string]$Rel, [string]$Path, [string]$Was) {
    $old = "$(Split-Path -Leaf $Path).old"
    T "$Rel SE HA SUSTITUIDO: el archivo que habia (SHA-256 $Was) no era el fijado de esta version y ahora esta el correcto, descargado y comprobado. El anterior NO se ha borrado: queda al lado como $old (en $(Split-Path -Parent $Path)). Para conservar el tuyo: cierra el juego, borra $(Split-Path -Leaf $Path), quita el .old del nombre del anterior y sigue estos pasos. $(Get-AllowMismatchHint)" "$Rel HAS BEEN REPLACED: the file that was there (SHA-256 $Was) was not this version's pinned one and the right one, downloaded and verified, is now in its place. The previous file was NOT deleted: it is kept beside it as $old (in $(Split-Path -Parent $Path)). To keep your own: close the game, delete $(Split-Path -Leaf $Path), remove .old from the previous file's name and follow these steps. $(Get-AllowMismatchHint)"
}

# The message of a required file that is still missing or wrong (ES / EN).
function Get-DepProblem([object]$Result, [bool]$DownloadsOff) {
    $rel = $Result.Rel
    if ($Result.Status -eq 'missing') {
        if ($DownloadsOff) { return (T "Falta $rel (descarga automatica desactivada)." "$rel is missing (automatic download is off).") }
        return (T "No se pudo obtener $rel ($($Result.Error)). Reintenta con internet, o descomprime de nuevo el ZIP completo." "Could not get $rel ($($Result.Error)). Try again online, or extract the whole ZIP again.")
    }
    $why = if ($DownloadsOff) { T 'descarga automatica desactivada' 'automatic download is off' } else { $Result.Error }
    return (T "$rel no es el archivo fijado de esta version y no se pudo reparar ($why). SHA-256 encontrado $($Result.Actual), esperado $($Result.Expected). El juego no se inicia con un archivo distinto: reintenta con internet, o descomprime de nuevo el ZIP completo. $(Get-AllowMismatchHint)" "$rel is not this version's pinned file and could not be repaired ($why). SHA-256 found $($Result.Actual), expected $($Result.Expected). The game does not start with a different file: try again online, or extract the whole ZIP again. $(Get-AllowMismatchHint)")
}

# A file kept on purpose that is not the pinned one: said on the screen and written down beside the program.
function Write-AllowedMismatch([object]$Result) {
    Write-Warning (T "$($Result.Rel) NO es el archivo fijado de esta version y se usa igual porque VICTORY_DEPS_ALLOW_MISMATCH=1. SHA-256 encontrado $($Result.Actual), esperado $($Result.Expected). No se ha comprobado de donde viene: usalo solo si lo pusiste tu." "$($Result.Rel) is NOT this version's pinned file and is used anyway because VICTORY_DEPS_ALLOW_MISMATCH=1. SHA-256 found $($Result.Actual), expected $($Result.Expected). Where it comes from was not checked: use it only if you put it there yourself.")
    try {
        $line = '{0} VICTORY_DEPS_ALLOW_MISMATCH=1 {1} found {2} expected {3}' -f [DateTime]::UtcNow.ToString('yyyy-MM-ddTHH:mm:ssZ'), $Result.Rel, $Result.Actual, $Result.Expected
        Add-Content -LiteralPath (Join-Path $Root 'deps-mismatch.log') -Value $line -Encoding utf8
    } catch { }
}

# -SelfTest: the decisions above with simulated local files; nothing is downloaded and $Root is not touched.
function Invoke-DepSelfTest {
    $dir = Join-Path ([IO.Path]::GetTempPath()) ("victory-deps-selftest-$PID-" + [guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Force $dir | Out-Null
    $failures = [System.Collections.Generic.List[string]]::new()
    $check = { param([string]$name, [bool]$passed) if ($passed) { Write-Host "  ok    $name" } else { Write-Host "  FAIL  $name" -ForegroundColor Red; $failures.Add($name) } }
    try {
        $good = [Text.Encoding]::ASCII.GetBytes('the pinned file')
        $other = [Text.Encoding]::ASCII.GetBytes('another file')
        $sha = Get-BytesSha256 $good
        $otherSha = Get-BytesSha256 $other
        $calls = @{ n = 0; case = 0 }
        $fetchGood = { $calls.n++; , $good }.GetNewClosure()
        $fetchOther = { $calls.n++; , $other }.GetNewClosure()
        $fetchFails = { $calls.n++; throw 'no network (simulated)' }.GetNewClosure()
        # A new folder per case, with dep.dll holding $content (not created when $content is $null).
        $new = { param([byte[]]$content) $calls.case = 1 + $calls['case']; $p = Join-Path $dir "case$($calls.case)\dep.dll"; if ($null -ne $content) { New-Item -ItemType Directory -Force (Split-Path -Parent $p) | Out-Null; [IO.File]::WriteAllBytes($p, $content) }; $p }

        $p = & $new $good; $calls.n = 0
        $r = Resolve-Dep -Rel 'dep.dll' -Path $p -Sha256 $sha -Fetch $fetchFails
        & $check 'pinned file present: ok, nothing fetched' ($r.Status -eq 'ok' -and $calls.n -eq 0)

        $p = & $new $null; $calls.n = 0
        $r = Resolve-Dep -Rel 'dep.dll' -Path $p -Sha256 $sha -Fetch $fetchGood
        & $check 'missing file: fetched and verified' ($r.Status -eq 'fetched' -and $calls.n -eq 1 -and (Get-Sha256 $p) -eq $sha)

        $p = & $new ([byte[]]@()); $calls.n = 0
        $r = Resolve-Dep -Rel 'dep.dll' -Path $p -Sha256 $sha -Fetch $fetchGood
        & $check 'empty file: treated as missing and fetched' ($r.Status -eq 'fetched' -and (Get-Sha256 $p) -eq $sha)

        $p = & $new $other; $calls.n = 0
        $r = Resolve-Dep -Rel 'dep.dll' -Path $p -Sha256 $sha -Fetch $fetchGood
        & $check 'different file: replaced by the pinned one, the old one kept as .old' ($r.Status -eq 'repaired' -and $r.Actual -eq $otherSha -and (Get-Sha256 $p) -eq $sha -and (Get-Sha256 "$p.old") -eq $otherSha)

        $p = & $new $other; $calls.n = 0
        $r = Resolve-Dep -Rel 'dep.dll' -Path $p -Sha256 $sha -Fetch $fetchFails
        & $check 'different file, download fails: mismatch, file untouched' ($r.Status -eq 'mismatch' -and $r.Error -like '*simulated*' -and (Get-Sha256 $p) -eq $otherSha)
        $messages = @('es', 'en' | ForEach-Object { $Language = $_; Get-DepProblem $r $false })
        & $check 'different file, download fails: the message names the way out in both languages' ($messages.Count -eq 2 -and $messages[0] -ne $messages[1] -and @($messages -notmatch 'setx VICTORY_DEPS_ALLOW_MISMATCH 1 .*-AllowMismatch').Count -eq 0)
        $notices = @('es', 'en' | ForEach-Object { $Language = $_; Get-DepReplacedNotice 'fsr\dep.dll' (Join-Path $dir 'fsr\dep.dll') $otherSha })
        & $check 'different file replaced: the notice names the file, the .old copy and how to keep your own, in both languages' ($notices.Count -eq 2 -and $notices[0] -ne $notices[1] -and @($notices | Where-Object { $_.Contains('fsr\dep.dll') -and $_.Contains('dep.dll.old') -and $_.Contains($otherSha) -and $_ -match 'setx VICTORY_DEPS_ALLOW_MISMATCH 1 ' -and $_ -match '-AllowMismatch' }).Count -eq 2)

        $p = & $new $other; $calls.n = 0
        $r = Resolve-Dep -Rel 'dep.dll' -Path $p -Sha256 $sha -Fetch $fetchOther
        $left = @(Get-ChildItem -LiteralPath (Split-Path -Parent $p) | ForEach-Object Name)
        & $check 'different file, download is not the pinned one either: mismatch, nothing written' ($r.Status -eq 'mismatch' -and (Get-Sha256 $p) -eq $otherSha -and $left.Count -eq 1)

        $p = & $new $null; $calls.n = 0
        $r = Resolve-Dep -Rel 'dep.dll' -Path $p -Sha256 $sha -Fetch $fetchOther
        & $check 'missing file, download is not the pinned one: missing, nothing written' ($r.Status -eq 'missing' -and -not (Test-Path -LiteralPath $p))

        $p = & $new $other
        $r = Resolve-Dep -Rel 'dep.dll' -Path $p -Sha256 $sha
        & $check 'different file, downloads off: mismatch' ($r.Status -eq 'mismatch' -and (Get-Sha256 $p) -eq $otherSha)
        & $check 'different file, downloads off: the message says so' ((Get-DepProblem $r $true) -match 'setx VICTORY_DEPS_ALLOW_MISMATCH 1 ')

        $p = & $new $null
        $r = Resolve-Dep -Rel 'dep.dll' -Path $p -Sha256 $sha
        & $check 'missing file, downloads off: missing' ($r.Status -eq 'missing')

        $p = & $new $other; $calls.n = 0
        $r = Resolve-Dep -Rel 'dep.dll' -Path $p -Sha256 $sha -Fetch $fetchGood -AllowMismatch
        & $check 'different file, mismatch allowed: kept, nothing fetched' ($r.Status -eq 'mismatch-allowed' -and $calls.n -eq 0 -and (Get-Sha256 $p) -eq $otherSha)

        $p = & $new $null; $calls.n = 0
        $r = Resolve-Dep -Rel 'dep.dll' -Path $p -Sha256 $sha -Fetch $fetchGood -AllowMismatch
        & $check 'missing file, mismatch allowed: still fetched and verified' ($r.Status -eq 'fetched' -and (Get-Sha256 $p) -eq $sha)

        # The table itself.
        & $check 'table: every pin is a lowercase SHA-256' (@($depTable | Where-Object { $_.Sha256 -cnotmatch '^[0-9a-f]{64}$' }).Count -eq 0)
        & $check 'table: no file is listed twice' (@($depTable.Rel | Sort-Object -Unique).Count -eq $depTable.Count)
        $urls = @($depMirrors) + @($depTable | Where-Object { $_.Source -eq 'package' } | ForEach-Object Url)
        & $check 'table: every URL is https' (@($urls | Where-Object { $_ -notlike 'https://*' }).Count -eq 0)
        & $check 'table: every required file can be fetched, and a package has its own pin' (@($depTable | Where-Object { ($_.Required -and $_.Source -notin 'release', 'package') -or ($_.Source -eq 'package' -and $_.PackageSha256 -cnotmatch '^[0-9a-f]{64}$') -or ($_.Source -eq 'release' -and -not $_.Name) }).Count -eq 0)
    } finally { Remove-Item -LiteralPath $dir -Recurse -Force -ErrorAction SilentlyContinue }
    Write-Host "self-test: $($failures.Count) failed"
    return $failures.Count
}

if ($DefineOnly) { return }
if ($SelfTest) { if (@(Invoke-DepSelfTest)[-1] -gt 0) { exit 1 } else { exit 0 } }

$problems = New-Object System.Collections.Generic.List[string]

# 1) Windows and GPU (information only, never blocks).
if (-not $FilesOnly) {
    try {
        $build = [Environment]::OSVersion.Version.Build
        if ($build -lt 19041) { Write-Warning (T "Windows build ${build}: hace falta Windows 10 2004 (19041) o superior; puede no arrancar." "Windows build ${build}: Windows 10 2004 (19041) or newer is required; it may not start.") }
        elseif ($build -lt 22000) { Write-Host (T "Windows 10 (build $build): se usa el D3D12Core.dll del paquete (necesario)." "Windows 10 (build $build): the package's D3D12Core.dll is used (needed).") }
    } catch { }
    try {
        $names = @(Get-CimInstance Win32_VideoController -ErrorAction Stop | ForEach-Object { $_.Name })
        if ($names.Count -gt 0) {
            if ($names -match 'AMD|Radeon') { }
            elseif ($names -match 'NVIDIA|GeForce|RTX') { Write-Warning (T 'GPU NVIDIA detectada: el camino NVIDIA es experimental (AMD Radeon es el probado).' 'NVIDIA GPU found: the NVIDIA path is experimental (AMD Radeon is the tested one).') }
            else { Write-Warning (T "GPU no probada: $($names -join ', '). Se necesita una GPU con Direct3D 12 (shader model 6.6) y driver reciente." "Untested GPU: $($names -join ', '). A Direct3D 12 GPU (shader model 6.6) with a recent driver is required.") }
        }
    } catch { }
}

# 2) The program and its own files.
if (-not (Test-Present (Join-Path $Root 'victory-amd.exe'))) {
    $problems.Add((T "No se encuentra victory-amd.exe en $Root. Descomprime el ZIP completo." "victory-amd.exe is not in $Root. Extract the whole ZIP."))
}
$fetchedAny = $false
foreach ($dep in @($depTable | Where-Object { $_.Required })) {
    # Missing, or there but not the pinned one: fetched and verified (unless the downloads are off), else it is an error.
    $fetch = if ($NoDownload) { $null } else { { Get-DepBytes $dep } }
    $result = Resolve-Dep -Rel $dep.Rel -Path (Join-Path $Root $dep.Rel) -Sha256 $dep.Sha256 -Fetch $fetch -AllowMismatch:$AllowMismatch
    switch ($result.Status) {
        'ok' { }
        { $_ -in 'fetched', 'repaired' } { $fetchedAny = $true }
        'mismatch-allowed' { Write-AllowedMismatch $result }
        default { $problems.Add((Get-DepProblem $result ([bool]$NoDownload))) }
    }
}
# Optional files (XeSS): said, never fetched, never an error (the launcher fetches them; the engine only loads them when
# XeSS is chosen).
try {
    $optional = @($depTable | Where-Object { -not $_.Required } | ForEach-Object { Resolve-Dep -Rel $_.Rel -Path (Join-Path $Root $_.Rel) -Sha256 $_.Sha256 -AllowMismatch:$AllowMismatch })
    $xessMissing = @($optional | Where-Object { $_.Status -eq 'missing' } | ForEach-Object Rel)
    if ($xessMissing.Count -gt 0) {
        Write-Host (T "Aviso: falta $($xessMissing -join ', '). Solo hace falta para XeSS (con FSR no se usa); el launcher lo descarga." "Note: $($xessMissing -join ', ') missing. Only needed for XeSS (FSR does not use it); the launcher downloads it.")
    }
    foreach ($result in $optional) {
        if ($result.Status -eq 'mismatch-allowed') { Write-AllowedMismatch $result }
        elseif ($result.Status -eq 'mismatch') {
            Write-Warning (T "$($result.Rel) no es el archivo fijado de esta version (SHA-256 $($result.Actual), esperado $($result.Expected)). Solo se carga si eliges XeSS; aqui no se descarga: vuelve a instalarlo desde el launcher, o borralo si no lo pusiste tu." "$($result.Rel) is not this version's pinned file (SHA-256 $($result.Actual), expected $($result.Expected)). It is only loaded if you choose XeSS; it is not fetched here: install it again from the launcher, or delete it if you did not put it there.")
        }
    }
} catch { }

# 3) Visual C++ runtime: beside the program or in Windows (never installed here: needs admin rights).
$vc = 'msvcp140.dll', 'vcruntime140.dll', 'vcruntime140_1.dll'
$vcMissing = @($vc | Where-Object { -not (Test-Path -LiteralPath (Join-Path $Root $_)) -and -not (Test-Path -LiteralPath (Join-Path $env:SystemRoot "System32\$_")) })
if ($vcMissing.Count -gt 0) {
    $problems.Add((T ("Falta el Visual C++ Redistributable x64 ($($vcMissing -join ', ')). Instalalo con: winget install --id Microsoft.VCRedist.2015+.x64  (o https://aka.ms/vs/17/release/vc_redist.x64.exe) y vuelve a abrir.") ("The x64 Visual C++ Redistributable is missing ($($vcMissing -join ', ')). Install it with: winget install --id Microsoft.VCRedist.2015+.x64  (or https://aka.ms/vs/17/release/vc_redist.x64.exe) and open this again.")))
} else {
    # Its version (only a note, never an error): the copy beside the program is the one Windows loads first, else System32's.
    try {
        $vcOld = @(foreach ($dll in $vc) {
            $path = Join-Path $Root $dll
            if (-not (Test-Path -LiteralPath $path -PathType Leaf)) { $path = Join-Path $env:SystemRoot "System32\$dll" }
            $info = [Diagnostics.FileVersionInfo]::GetVersionInfo($path)
            $have = [version]::new($info.FileMajorPart, $info.FileMinorPart, $info.FileBuildPart, $info.FilePrivatePart)
            if ($have -lt $vcMinimum) { "$dll $have ($path)" }
        })
        if ($vcOld.Count -gt 0) {
            Write-Warning (T "El Visual C++ Redistributable x64 es anterior a $vcMinimum ($($vcOld -join '; ')). El juego intenta arrancar igual; si se cierra al empezar, actualizalo con: winget install --id Microsoft.VCRedist.2015+.x64" "The x64 Visual C++ Redistributable is older than $vcMinimum ($($vcOld -join '; ')). The game tries to start anyway; if it closes at the start, update it with: winget install --id Microsoft.VCRedist.2015+.x64")
        }
    } catch { }
}

if ($problems.Count -gt 0) {
    foreach ($p in $problems) { Write-Host "ERROR: $p" -ForegroundColor Red }
    exit 1
}
if ($fetchedAny) { Write-Host (T 'Dependencias completas.' 'Dependencies complete.') }
exit 0
