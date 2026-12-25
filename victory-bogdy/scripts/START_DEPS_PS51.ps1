# VIctory Bogdy V3.0: starter for playing WITHOUT the launcher and WITHOUT PowerShell 7 installed.
# It runs on Windows PowerShell 5.1 (powershell.exe, which every Windows 10/11 has): no pwsh features are used
# (no ternary, no ??, no [Convert]::ToHexString, no SHA256.HashData). START_PACKAGE.cmd (JUGAR.cmd / PLAY.cmd /
# PREPARAR.cmd) calls it first; it makes sure the two things the other scripts need are there, then hands the
# path of pwsh.exe back so that the .cmd can start PLAY_AMD.ps1 / PREPARE_AMD.ps1 with it.
#
#   1. PowerShell 7: looked for in the usual places and in PATH, and tried (it has to start and be 64-bit); if none works, the same portable copy the
#      launcher uses (PowerShell 7.7.1 x64, four release parts of the project's web) is downloaded, checked by SHA-256
#      (the whole ZIP and pwsh.exe) and unpacked into %LOCALAPPDATA%\VIctoryBogdy\launcher (the launcher's own folder:
#      both share it). PATH and policy are not changed.
#   2. Visual C++ Redistributable x64: its VERSION is read from system32 (minimum 14.44); when missing or older it is
#      downloaded from Microsoft (aka.ms/vc14), its Authenticode signature (Microsoft Corporation) and its own version
#      are checked, and it is run with /install /quiet /norestart (Windows asks for administrator permission).
#      Microsoft changes that installer with every release, so no SHA-256 can be pinned: the signature is the check,
#      and the version is read again afterwards.
#
# Nothing else is installed. Offline (or -NoDownload, or VICTORY_NO_AUTO_DEPS=1): it only reports what is missing.
# Exit code: 0 = both there; 2 = PowerShell 7 missing; 3 = Visual C++ missing or older (PowerShell 7 is there).
param(
    # Folder of victory-amd.exe (default: the parent of this script's folder). Only used for an app-local VC++ copy.
    [string]$Root,
    # A file that receives the full path of pwsh.exe (UTF-8, no BOM, no newline) when it is found or installed.
    [string]$PwshOut,
    [switch]$NoDownload,
    [ValidateSet('auto', 'es', 'en')][string]$Language = 'auto',
    # Test this script's own logic with simulated files (no network, nothing installed) and exit: 0 = all pass.
    [switch]$SelfTest
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 2.0

$script:PortableName = 'PowerShell-7.7.1-win-x64'
$script:PortableTag = 'launcher-v1.7.2'
$script:ProjectWeb = 'https://git.victorybogdy.com/victory-bogdy/victory-bogdy'
$script:PartSizes = @(41943040, 41943040, 41943040, 3160015)
$script:ArchiveSha = 'd540e4f74293d43ae0b8d533d716af30297adf784bb547a46a739c906daf7207'
$script:PwshExeSha = '1d95a10b09d3d2de2afbd95b2094a7de1c4c7196381b73c4a47cb3338109861d'
$script:PortableFiles = @('pwsh.dll', 'hostfxr.dll', 'coreclr.dll', 'System.Management.Automation.dll', 'System.Private.CoreLib.dll', 'pwsh.runtimeconfig.json', 'pwsh.deps.json', 'LICENSE.txt', 'ThirdPartyNotices.txt')
$script:VcUrl = 'https://aka.ms/vc14/vc_redist.x64.exe'
$script:VcMin = [version]'14.44.0.0'
$script:VcFiles = @('msvcp140.dll', 'vcruntime140.dll', 'vcruntime140_1.dll')

function Get-Text([string]$Es, [string]$En) {
    $lang = $Language
    if ($lang -eq 'auto') { $lang = (Get-UICulture).TwoLetterISOLanguageName }
    if ($lang -eq 'es') { return $Es }
    return $En
}

function Get-Sha256([string]$Path) {
    # Get-FileHash exists in 5.1; the hex is upper case there.
    return (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
}

function Get-Sha256OfStream([System.IO.Stream]$Stream) {
    $sha = [System.Security.Cryptography.SHA256]::Create()
    try { return ([BitConverter]::ToString($sha.ComputeHash($Stream)) -replace '-', '').ToLowerInvariant() } finally { $sha.Dispose() }
}

# The version of a file as System.Version (FileVersionInfo's four numbers), or $null when it has none.
function Get-FileVersionOf([string]$Path) {
    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) { return $null }
    $v = (Get-Item -LiteralPath $Path).VersionInfo
    if ($null -eq $v -or $v.FileMajorPart -eq 0) { return $null }
    return New-Object System.Version -ArgumentList $v.FileMajorPart, $v.FileMinorPart, $v.FileBuildPart, $v.FilePrivatePart
}

# 'missing' | 'old' | 'ok' for the Visual C++ runtime in $System (and an app-local copy in $App, which Windows loads first).
function Get-VcState([string]$App, [string]$System, [version]$Min) {
    $oldest = $null
    foreach ($name in $script:VcFiles) {
        $path = $null
        if ($App -and (Test-Path -LiteralPath (Join-Path $App $name) -PathType Leaf)) { $path = Join-Path $App $name }
        elseif (Test-Path -LiteralPath (Join-Path $System $name) -PathType Leaf) { $path = Join-Path $System $name }
        else { return 'missing' }
        $v = Get-FileVersionOf $path
        if ($null -ne $v -and ($null -eq $oldest -or $v -lt $oldest)) { $oldest = $v }
    }
    # Files with no readable version are present, not old (no install loop on a PC that cannot be read).
    if ($null -ne $oldest -and $oldest -lt $Min) { return 'old' }
    return 'ok'
}

# The verified portable copy in $Dir: pwsh.exe, its runtime files and the pinned SHA-256 of pwsh.exe.
function Test-Portable([string]$Dir) {
    $exe = Join-Path $Dir 'pwsh.exe'
    if (-not (Test-Path -LiteralPath $exe -PathType Leaf)) { return $null }
    foreach ($f in $script:PortableFiles) { if (-not (Test-Path -LiteralPath (Join-Path $Dir $f) -PathType Leaf)) { return $null } }
    if ((Get-Sha256 $exe) -ne $script:PwshExeSha) { return $null }
    return $exe
}

# Full paths to try for an installed PowerShell 7, in the order the launcher looks (absolute paths only).
function Get-PwshCandidates {
    $list = New-Object System.Collections.Generic.List[string]
    foreach ($var in @('ProgramW6432', 'ProgramFiles', 'ProgramFiles(x86)')) {
        $dir = [Environment]::GetEnvironmentVariable($var)
        if ($dir) { $list.Add((Join-Path $dir 'PowerShell\7\pwsh.exe')) }
    }
    $local = $env:LOCALAPPDATA
    if ($local) {
        $list.Add((Join-Path $local 'Programs\PowerShell\7\pwsh.exe'))
        $list.Add((Join-Path $local 'Microsoft\PowerShell\7\pwsh.exe'))
        $list.Add((Join-Path $local 'Microsoft\WindowsApps\pwsh.exe'))
    }
    foreach ($root in @('HKLM:', 'HKCU:')) {
        try {
            $p = (Get-ItemProperty -LiteralPath "$root\Software\Microsoft\Windows\CurrentVersion\App Paths\pwsh.exe" -ErrorAction Stop).'(default)'
            if ($p) { $list.Add($p.Trim('"')) }
        } catch { }
    }
    foreach ($dir in ($env:PATH -split ';')) {
        if ($dir -and [System.IO.Path]::IsPathRooted($dir)) { $list.Add((Join-Path $dir 'pwsh.exe')) }
    }
    return $list.ToArray()
}

# Why pwsh.exe at $Path cannot be used, or '' when it can: it is started once and has to answer that it is a 64-bit
# process, within $Seconds. An installed one that Windows refuses to start (the Store's copy without its licence) or a
# 32-bit one (Program Files (x86)) was taken as it was, and every start then failed the same way.
function Get-PwshFault([string]$Path, [int]$Seconds = 60) {
    $process = $null
    try {
        $start = New-Object System.Diagnostics.ProcessStartInfo
        $start.FileName = $Path
        $start.Arguments = '-NoLogo -NoProfile -NonInteractive -Command "[Environment]::Is64BitProcess"'
        $start.UseShellExecute = $false
        $start.CreateNoWindow = $true
        $start.RedirectStandardOutput = $true
        $start.RedirectStandardError = $true
        $process = [System.Diagnostics.Process]::Start($start)
        $out = $process.StandardOutput.ReadToEndAsync()
        $err = $process.StandardError.ReadToEndAsync()
        if (-not $process.WaitForExit($Seconds * 1000)) {
            try { $process.Kill() } catch { }
            return (Get-Text ('no respondio en {0} s' -f $Seconds) ('no answer in {0} s' -f $Seconds))
        }
        # A child it left behind can hold the pipe open: the answer is not waited for longer than that.
        $said = ''
        if ($out.Wait(5000)) { $said = $out.Result.Trim() }
        if ($said -eq 'True') { return '' }
        if ($said -eq 'False') { return (Get-Text 'es de 32 bits' 'it is a 32-bit one') }
        return (Get-Text ('termino con el codigo {0} sin responder' -f $process.ExitCode) ('it ended with code {0} and no answer' -f $process.ExitCode))
    } catch {
        $e = $_.Exception
        if ($e.InnerException) { $e = $e.InnerException }
        return (Get-Text ('Windows no lo arranca: ' + $e.Message) ('Windows does not start it: ' + $e.Message))
    } finally { if ($process) { $process.Dispose() } }
}

# The first of $Candidates that is there and works; each one is tried once and an unusable one is said.
function Select-Pwsh([string[]]$Candidates, [int]$Seconds = 60) {
    $tried = @{}
    foreach ($p in $Candidates) {
        if (-not $p -or -not [System.IO.Path]::IsPathRooted($p) -or $tried.ContainsKey($p)) { continue }
        $tried[$p] = $true
        if (-not (Test-Path -LiteralPath $p -PathType Leaf)) { continue }
        $fault = Get-PwshFault $p $Seconds
        if (-not $fault) { return $p }
        Write-Host (Get-Text ('PowerShell 7 en {0} no se puede usar ({1}): se busca otro.' -f $p, $fault) ('PowerShell 7 at {0} cannot be used ({1}): looking for another one.' -f $p, $fault))
    }
    return $null
}

function Find-Pwsh {
    $found = Select-Pwsh (Get-PwshCandidates)
    if ($found) { return $found }
    if ($env:LOCALAPPDATA) {
        $portable = Test-Portable (Join-Path $env:LOCALAPPDATA ('VIctoryBogdy\launcher\' + $script:PortableName))
        if ($portable) { return $portable }
    }
    return $null
}

function Initialize-Network {
    # Windows PowerShell 5.1 may default to old TLS: ask for TLS 1.2 (and 1.3 where the system has it).
    try { [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12 } catch { }
    $script:ProgressPreference = 'SilentlyContinue'
}

function Save-Download([string]$Url, [string]$Path) {
    Invoke-WebRequest -UseBasicParsing -Uri $Url -OutFile $Path -TimeoutSec 600 | Out-Null
}

# Downloads the four release parts, joins them, checks the whole ZIP and pwsh.exe by SHA-256 and moves the copy into place.
function Install-Portable {
    $root = Join-Path $env:LOCALAPPDATA 'VIctoryBogdy\launcher'
    $dir = Join-Path $root $script:PortableName
    $work = Join-Path $root ($script:PortableName + '.' + $PID + '.tmp')
    New-Item -ItemType Directory -Force -Path $work | Out-Null
    try {
        $zip = Join-Path $work 'portable.zip'
        $out = [System.IO.File]::Create($zip)
        try {
            for ($i = 0; $i -lt $script:PartSizes.Count; $i++) {
                $part = Join-Path $work ('part{0:D3}' -f ($i + 1))
                Save-Download ('{0}/releases/download/{1}/{2}.zip.{3:D3}' -f $script:ProjectWeb, $script:PortableTag, $script:PortableName, ($i + 1)) $part
                if ((Get-Item -LiteralPath $part).Length -ne $script:PartSizes[$i]) { throw ('part {0} has the wrong size' -f ($i + 1)) }
                $in = [System.IO.File]::OpenRead($part)
                try { $in.CopyTo($out) } finally { $in.Dispose() }
                Remove-Item -LiteralPath $part -Force
            }
        } finally { $out.Dispose() }
        if ((Get-Sha256 $zip) -ne $script:ArchiveSha) { throw 'the PowerShell 7 archive is not the expected one (SHA-256): nothing was installed' }
        Add-Type -AssemblyName System.IO.Compression.FileSystem
        $stage = Join-Path $work 'new'
        [System.IO.Compression.ZipFile]::ExtractToDirectory($zip, $stage)
        if (-not (Test-Portable $stage)) { throw 'the unpacked PowerShell 7 is incomplete or not the expected one: nothing was installed' }
        if (Test-Portable $dir) { return (Join-Path $dir 'pwsh.exe') }
        if (Test-Path -LiteralPath $dir) { Remove-Item -LiteralPath $dir -Recurse -Force }
        Move-Item -LiteralPath $stage -Destination $dir
        return (Join-Path $dir 'pwsh.exe')
    } finally {
        Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
    }
}

# True when the file is validly signed by Microsoft Corporation.
function Test-MicrosoftSigned([string]$Path) {
    $sig = Get-AuthenticodeSignature -LiteralPath $Path
    if ($sig.Status -ne 'Valid') { return $false }
    return ($sig.SignerCertificate.Subject -match '(^|, )O=Microsoft Corporation(,|$)')
}

function Install-VcRedist {
    $dir = Join-Path ([IO.Path]::GetTempPath()) ('victory-vcredist-' + $PID)
    New-Item -ItemType Directory -Force -Path $dir | Out-Null
    try {
        $exe = Join-Path $dir 'vc_redist.x64.exe'
        Save-Download $script:VcUrl $exe
        if (-not (Test-MicrosoftSigned $exe)) { throw 'the download is not signed by Microsoft: nothing was run' }
        $v = Get-FileVersionOf $exe
        if ($null -ne $v -and $v -lt $script:VcMin) { throw ('the download is version {0}, older than the {1} the program needs: nothing was run' -f $v, $script:VcMin) }
        $p = Start-Process -FilePath $exe -ArgumentList @('/install', '/quiet', '/norestart') -Verb RunAs -Wait -PassThru
        # 0 = installed, 1638 = a newer one is there, 3010 = installed, a restart finishes it.
        if (@(0, 1638, 3010) -notcontains $p.ExitCode) { throw ('the Visual C++ installer ended with code {0}' -f $p.ExitCode) }
        return $p.ExitCode
    } finally {
        Remove-Item -LiteralPath $dir -Recurse -Force -ErrorAction SilentlyContinue
    }
}

# The code page cmd.exe reads the path file in with "set /p": the console's (OEM: 850, 437...), not UTF-8.
function Get-ConsoleCodePage {
    try { $cp = [Console]::OutputEncoding.CodePage; if ($cp -gt 0) { return $cp } } catch {}
    return [Globalization.CultureInfo]::CurrentCulture.TextInfo.OEMCodePage
}

# The 8.3 short form of an existing file ("" when there is none: 8.3 names off on that disk, or no file).
function Get-ShortPath([string]$Path) {
    try { return (New-Object -ComObject Scripting.FileSystemObject).GetFile($Path).ShortPath } catch { return '' }
}

function Test-Ascii([string]$Text) { return ($Text -cmatch '^[\x20-\x7E]*$') }

# Audit A #3: the bytes START_PACKAGE.cmd reads back with "set /p" for pwsh.exe at $Path, or $null when no form of it
# survives that (cmd then looks on PATH, "where pwsh"). A user name with accents (Jose with an accent, Inigo with a tilde)
# put the portable copy, under %LOCALAPPDATA%, out of reach when the path was written in UTF-8. In order:
#  1. plain ASCII, as it is;
#  2. under %LOCALAPPDATA% with an ASCII rest: "LOCALAPPDATA|<rest>", which cmd turns back with its own %LOCALAPPDATA%
#     (cmd's variables are Unicode, its file reads are not);
#  3. the 8.3 short path when it is ASCII;
#  4. the console code page's bytes when the path goes there and back unchanged.
function Get-PwshOutBytes([string]$Path, [string]$LocalAppData, [string]$ShortPath, [int]$CodePage) {
    $ascii = [Text.Encoding]::ASCII
    if (Test-Ascii $Path) { return $ascii.GetBytes($Path) }
    if ($LocalAppData) {
        $base = $LocalAppData.TrimEnd('\') + '\'
        if ($Path.StartsWith($base, [StringComparison]::OrdinalIgnoreCase)) {
            $rest = $Path.Substring($base.Length)
            if (Test-Ascii $rest) { return $ascii.GetBytes('LOCALAPPDATA|' + $rest) }
        }
    }
    if ($ShortPath -and (Test-Ascii $ShortPath)) { return $ascii.GetBytes($ShortPath) }
    try {
        $enc = [Text.Encoding]::GetEncoding($CodePage, [Text.EncoderFallback]::ExceptionFallback, [Text.DecoderFallback]::ExceptionFallback)
        $bytes = $enc.GetBytes($Path)
        if ($enc.GetString($bytes) -ceq $Path -and @($bytes | Where-Object { $_ -lt 32 }).Count -eq 0) { return $bytes }
    } catch {}
    return $null
}

function Write-PwshOut([string]$Path) {
    if (-not $PwshOut) { return }
    $bytes = Get-PwshOutBytes $Path $env:LOCALAPPDATA (Get-ShortPath $Path) (Get-ConsoleCodePage)
    if ($null -eq $bytes) {
        Write-Host (Get-Text ('No se puede pasar la ruta de PowerShell 7 al arrancador ({0}); se busca pwsh en el PATH.' -f $Path) ('The PowerShell 7 path cannot be handed to the starter ({0}); pwsh is looked for on PATH.' -f $Path))
        return
    }
    [System.IO.File]::WriteAllBytes($PwshOut, [byte[]]$bytes)
}

# ---------------------------------------------------------------------------------------------------------------------
# Self test: the logic above with simulated files (no network, nothing installed). Runs on 5.1 and on 7.
# ---------------------------------------------------------------------------------------------------------------------
function Invoke-SelfTest {
    $fail = 0
    function Check([bool]$Ok, [string]$Name) { if ($Ok) { Write-Host "ok   $Name" } else { Write-Host "FAIL $Name"; $script:selfFail++ } }
    $script:selfFail = 0
    $tmp = Join-Path ([IO.Path]::GetTempPath()) ('victory-ps51-selftest-' + $PID)
    New-Item -ItemType Directory -Force -Path $tmp | Out-Null
    try {
        # Hashing a known text (the SHA-256 of "abc").
        $f = Join-Path $tmp 'abc.txt'
        [IO.File]::WriteAllText($f, 'abc', (New-Object System.Text.UTF8Encoding($false)))
        Check ((Get-Sha256 $f) -eq 'ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad') 'sha256 of a file'
        # Versions: numbers, not text.
        Check ([version]'14.9.0.0' -lt [version]'14.10.0.0') 'versions are compared as numbers'
        Check ([version]'14.43.34808.0' -lt $script:VcMin) '14.43 is older than the minimum'
        Check ([version]'14.50.35719.0' -gt $script:VcMin) '14.50 is newer than the minimum'
        # A folder without the three libraries is "missing"; files with no version are "ok" (present, unreadable).
        $sys = Join-Path $tmp 'sys'; New-Item -ItemType Directory -Force -Path $sys | Out-Null
        Check ((Get-VcState '' $sys $script:VcMin) -eq 'missing') 'no Visual C++ files: missing'
        foreach ($n in $script:VcFiles) { [IO.File]::WriteAllText((Join-Path $sys $n), 'x') }
        Check ((Get-VcState '' $sys $script:VcMin) -eq 'ok') 'unreadable versions are not held against it'
        Remove-Item (Join-Path $sys 'vcruntime140.dll')
        Check ((Get-VcState '' $sys $script:VcMin) -eq 'missing') 'one file gone: missing'
        # The real system folder: just that it answers with one of the three words.
        $real = Get-VcState '' (Join-Path $env:SystemRoot 'System32') $script:VcMin
        Check (@('missing', 'old', 'ok') -contains $real) ('the real system answers: ' + $real)
        # A portable copy that is not complete is not taken.
        $pd = Join-Path $tmp 'portable'; New-Item -ItemType Directory -Force -Path $pd | Out-Null
        [IO.File]::WriteAllText((Join-Path $pd 'pwsh.exe'), 'damaged')
        Check ($null -eq (Test-Portable $pd)) 'a damaged portable copy is refused'
        # Candidates are all absolute paths.
        $bad = @(Get-PwshCandidates | Where-Object { -not [IO.Path]::IsPathRooted($_) })
        Check ($bad.Count -eq 0) 'every pwsh candidate is an absolute path'
        # An installed PowerShell is tried before it is taken. Small programs made here stand in for pwsh.exe.
        if ($PSVersionTable.PSVersion.Major -le 5) {
            $code = 'public static class P { public static int Main() { %BODY% } }'
            $fakes = @{ good = 'System.Console.WriteLine("True"); return 0;'; bits32 = 'System.Console.WriteLine("False"); return 0;'
                silent = 'return 5;'; hangs = 'System.Threading.Thread.Sleep(20000); return 0;' }
            foreach ($n in @($fakes.Keys)) {
                $d = Join-Path $tmp $n; New-Item -ItemType Directory -Force -Path $d | Out-Null
                $exe = Join-Path $d 'pwsh.exe'
                Add-Type -TypeDefinition ($code.Replace('%BODY%', $fakes[$n]).Replace('class P', "class P$n")) -OutputAssembly $exe -OutputType ConsoleApplication
                $fakes[$n] = $exe
            }
            $broken = Join-Path $pd 'pwsh.exe'
            Check ('' -eq (Get-PwshFault $fakes.good)) 'a 64-bit answer: taken'
            Check ('' -ne (Get-PwshFault $fakes.bits32)) 'a 32-bit answer: refused'
            Check ('' -ne (Get-PwshFault $fakes.silent)) 'an end with no answer: refused'
            Check ('' -ne (Get-PwshFault $broken)) 'a file Windows does not start: refused'
            $watch = [Diagnostics.Stopwatch]::StartNew()
            Check ('' -ne (Get-PwshFault $fakes.hangs 1)) 'no answer in time: refused'
            Check ($watch.Elapsed.TotalSeconds -lt 10) 'and not waited for'
            Check ((Select-Pwsh @($broken, $fakes.bits32, (Join-Path $tmp 'none.exe'), $fakes.silent, $fakes.good)) -eq $fakes.good) 'the first one that works is taken, past those that do not'
            Check ($null -eq (Select-Pwsh @($broken, $fakes.bits32))) 'none works: none is taken'
        } else { Write-Host 'skip the stand-ins for pwsh.exe: Windows PowerShell 5.1 makes them' }
        # The pinned numbers match the launcher's (pwsh.rs).
        Check ($script:ArchiveSha.Length -eq 64 -and $script:PwshExeSha.Length -eq 64) 'pinned hashes are 64 hex digits'
        Check ((($script:PartSizes | Measure-Object -Sum).Sum) -eq 128989135) 'the four parts add up to the archive size'
        # Output file: UTF-8 without BOM, no newline.
        $o = Join-Path $tmp 'out.txt'; $script:PwshOut = $o; Write-PwshOut 'C:\x y\pwsh.exe'
        $bytes = [IO.File]::ReadAllBytes($o)
        Check ($bytes.Length -eq 15 -and $bytes[0] -eq 67) 'the path file has no BOM and no newline'
        # Audit A #3: a user name with accents (built from code points: this file stays ASCII for 5.1).
        $jose = 'Jos' + [char]0x00E9; $inigo = 'I' + [char]0x00F1 + 'igo'
        $lad = "C:\Users\$jose\AppData\Local"
        $portable = "$lad\VIctoryBogdy\launcher\PowerShell-7\pwsh.exe"
        $b = Get-PwshOutBytes $portable $lad '' 850
        Check ([Text.Encoding]::ASCII.GetString($b) -ceq 'LOCALAPPDATA|VIctoryBogdy\launcher\PowerShell-7\pwsh.exe') 'an accented %LOCALAPPDATA%: written as LOCALAPPDATA|rest'
        $b = Get-PwshOutBytes "D:\$inigo\pwsh\pwsh.exe" $lad 'D:\INIGO~1\pwsh\pwsh.exe' 850
        Check ([Text.Encoding]::ASCII.GetString($b) -ceq 'D:\INIGO~1\pwsh\pwsh.exe') 'elsewhere: the ASCII 8.3 short path'
        $b = Get-PwshOutBytes "D:\$inigo\pwsh.exe" $lad '' 850
        Check ($null -ne $b -and $b.Length -eq 17 -and $b[4] -eq 0xA4) 'no short path: the console code page (850: n-tilde is 0xA4)'
        $b = Get-PwshOutBytes ('D:\' + [char]0x4E2D + '\pwsh.exe') $lad '' 850
        Check ($null -eq $b) 'a path code page 850 cannot hold: nothing written (cmd looks on PATH)'
        Check ([Text.Encoding]::ASCII.GetString((Get-PwshOutBytes 'C:\x y\pwsh.exe' $lad '' 850)) -ceq 'C:\x y\pwsh.exe') 'ASCII: as it is'
    } finally { Remove-Item -LiteralPath $tmp -Recurse -Force -ErrorAction SilentlyContinue }
    if ($script:selfFail -gt 0) { Write-Host ("{0} check(s) failed" -f $script:selfFail); exit 1 }
    Write-Host 'self test: all pass'
    exit 0
}

if ($SelfTest) { Invoke-SelfTest }

# ---------------------------------------------------------------------------------------------------------------------
# Main
# ---------------------------------------------------------------------------------------------------------------------
if (-not $Root) { $Root = Split-Path -Parent $PSScriptRoot }
$offline = $NoDownload -or ($env:VICTORY_NO_AUTO_DEPS -eq '1')
$code = 0
Initialize-Network

# 1. PowerShell 7.
$pwsh = Find-Pwsh
if (-not $pwsh) {
    if ($offline) {
        Write-Host (Get-Text 'Falta PowerShell 7 y las descargas automaticas estan apagadas. Instalalo con: winget install --id Microsoft.PowerShell' 'PowerShell 7 is missing and automatic downloads are off. Install it with: winget install --id Microsoft.PowerShell')
    } else {
        Write-Host (Get-Text 'Falta PowerShell 7: se descarga la copia portatil verificada (unos 123 MB, una sola vez)...' 'PowerShell 7 is missing: downloading the verified portable copy (about 123 MB, once)...')
        try { $pwsh = Install-Portable }
        catch {
            Write-Host (Get-Text ('No se pudo instalar PowerShell 7: ' + $_.Exception.Message) ('PowerShell 7 could not be installed: ' + $_.Exception.Message))
            Write-Host (Get-Text 'Sin internet: conectate una vez, o instalalo con: winget install --id Microsoft.PowerShell' 'Offline: connect once, or install it with: winget install --id Microsoft.PowerShell')
        }
    }
}
if ($pwsh) { Write-PwshOut $pwsh } else { $code = 2 }

# 2. Visual C++ (version, not only presence).
$system = Join-Path $env:SystemRoot 'System32'
$state = Get-VcState $Root $system $script:VcMin
if ($state -ne 'ok') {
    if ($offline) {
        Write-Host (Get-Text ('Visual C++ x64: estado ' + $state + ' (se necesita 14.44 o mas) y las descargas estan apagadas. Instalalo desde https://aka.ms/vc14/vc_redist.x64.exe') ('Visual C++ x64: state ' + $state + ' (14.44 or newer is needed) and downloads are off. Install it from https://aka.ms/vc14/vc_redist.x64.exe'))
    } else {
        Write-Host (Get-Text 'Visual C++ x64 falta o es antiguo: se descarga de Microsoft y se instala (Windows pedira permiso)...' 'Visual C++ x64 is missing or old: downloading it from Microsoft and installing it (Windows will ask for permission)...')
        try {
            $exit = Install-VcRedist
            $state = Get-VcState $Root $system $script:VcMin
            if ($exit -eq 3010) { Write-Host (Get-Text 'Visual C++ instalado: Windows pide reiniciar para terminar.' 'Visual C++ installed: Windows asks for a restart to finish.') }
        } catch {
            Write-Host (Get-Text ('No se pudo instalar Visual C++: ' + $_.Exception.Message) ('Visual C++ could not be installed: ' + $_.Exception.Message))
        }
    }
    if ($state -ne 'ok' -and $code -eq 0) { $code = 3 }
}
exit $code
