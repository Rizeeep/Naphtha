# VIctory Suspect: reads the counts file of a SUSPECT_PROFILE=1 run (<log>.profile.tsv) and names what the log's
# RVAs are. Our own image (the Rust code) is resolved with the build's PDB (scripts\build-engine.ps1 keeps it beside
# victory-suspect.exe as victory-suspect.pdb) into function names; the title's image has no symbols, so its samples are
# grouped by 4 KiB page (and 16-byte bucket) to find the hot code; DLL places are named by their export.
#   .\PROFILE_REPORT.ps1 -Tsv last-run.profile.tsv -Pdb ...\victory-suspect.pdb [-Exe ...\victory-suspect.exe] [-Top 40]
#                        [-Class 'title:main*'] [-Save]
# -Exe: the run's victory-suspect.exe (default: the one beside the PDB); dbghelp finds the PDB from the exe's GUID.
# -Class: only the thread classes matching this wildcard (default all). -Save: also writes <tsv>.report.txt.
# Needs only dbghelp.dll (in Windows); no admin, no downloads.
param(
    [Parameter(Mandatory)][string]$Tsv,
    [string]$Pdb,
    [string]$Exe,
    [int]$Top = 30,
    [string]$Class = '*',
    [switch]$Save
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

if ($Save) { Start-Transcript -LiteralPath "$Tsv.report.txt" -Force | Out-Null }
try {

# --- dbghelp: the exe as a module (it finds the PDB), SymFromAddr for names ------------------------------------------
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class ProfileSyms {
    [DllImport("dbghelp.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    static extern bool SymInitializeW(IntPtr process, string path, bool invade);
    [DllImport("dbghelp.dll")]
    static extern uint SymSetOptions(uint options);
    [DllImport("dbghelp.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    static extern ulong SymLoadModuleExW(IntPtr process, IntPtr file, string image, string name, ulong baseAddress, uint size, IntPtr data, uint flags);
    [DllImport("dbghelp.dll", SetLastError = true)]
    static extern bool SymFromAddr(IntPtr process, ulong address, out ulong displacement, IntPtr symbol);
    [DllImport("dbghelp.dll", SetLastError = true)]
    static extern bool SymQueryInlineTrace(IntPtr process, ulong start, uint startContext, ulong startReturn, ulong current, out uint currentContext, out uint currentIndex);
    [DllImport("dbghelp.dll", SetLastError = true)]
    static extern bool SymFromInlineContext(IntPtr process, ulong address, uint context, out ulong displacement, IntPtr symbol);
    [DllImport("dbghelp.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    static extern bool SymGetLineFromInlineContextW(IntPtr process, ulong address, uint context, ulong moduleBase, out uint displacement, IntPtr line);
    static readonly IntPtr Process = new IntPtr(0x5052);
    static IntPtr lineBuffer;
    const int NameAt = 84, MaxName = 1024;
    static IntPtr buffer;
    static ulong module;
    public static string Load(string exe, string searchPath) {
        SymSetOptions(0x2 | 0x10 | 0x200 | 0x80000);
        if (!SymInitializeW(Process, searchPath, false)) return "SymInitialize failed: " + Marshal.GetLastWin32Error();
        module = SymLoadModuleExW(Process, IntPtr.Zero, exe, null, 0, 0, IntPtr.Zero, 0);
        if (module == 0) return "SymLoadModuleEx failed: " + Marshal.GetLastWin32Error();
        buffer = Marshal.AllocHGlobal(NameAt + MaxName + 8);
        lineBuffer = Marshal.AllocHGlobal(64);
        return null;
    }
    // The innermost function inlined at the address, with its source file and line (inlining is heavy in the fat-LTO build).
    public static string Inline(uint rva) {
        if (buffer == IntPtr.Zero) return null;
        ulong a = module + rva, d;
        uint context, index;
        if (!SymQueryInlineTrace(Process, a, 0, a, a, out context, out index)) return null;
        for (int i = 0; i < NameAt + MaxName + 8; i += 8) Marshal.WriteInt64(buffer, i, 0);
        Marshal.WriteInt32(buffer, 0, 88);
        Marshal.WriteInt32(buffer, 80, MaxName);
        if (!SymFromInlineContext(Process, a, context, out d, buffer)) return null;
        int len = Math.Min(Marshal.ReadInt32(buffer, 76), MaxName);
        string name = Marshal.PtrToStringAnsi(IntPtr.Add(buffer, NameAt), len);
        for (int i = 0; i < 64; i += 8) Marshal.WriteInt64(lineBuffer, i, 0);
        Marshal.WriteInt32(lineBuffer, 0, 40);
        uint ld;
        if (SymGetLineFromInlineContextW(Process, a, context, module, out ld, lineBuffer)) {
            string file = Marshal.PtrToStringUni(Marshal.ReadIntPtr(lineBuffer, 24));
            if (file != null) name += "  " + file.Substring(file.LastIndexOfAny(new[] { '\\', '/' }) + 1) + ":" + Marshal.ReadInt32(lineBuffer, 16);
        }
        return name;
    }
    public static string Name(uint rva) {
        if (buffer == IntPtr.Zero) return null;
        for (int i = 0; i < NameAt + MaxName + 8; i += 8) Marshal.WriteInt64(buffer, i, 0);
        Marshal.WriteInt32(buffer, 0, 88);
        Marshal.WriteInt32(buffer, 80, MaxName);
        ulong d;
        if (!SymFromAddr(Process, module + rva, out d, buffer)) return null;
        int len = Marshal.ReadInt32(buffer, 76);
        if (len > MaxName) len = MaxName;
        return Marshal.PtrToStringAnsi(IntPtr.Add(buffer, NameAt), len);
    }
}
'@

# Legacy Rust mangling (_ZN...17h<hash>E), if the PDB hands back a mangled name.
function Convert-RustName([string]$n) {
    if ($n -notmatch '^_ZN(\d.*)E$') { return $n }
    $rest = $Matches[1]; $parts = @()
    while ($rest -match '^(\d+)(.*)$') {
        $len = [int]$Matches[1]; $rest = $Matches[2]
        if ($len -gt $rest.Length) { break }
        $parts += $rest.Substring(0, $len); $rest = $rest.Substring($len)
    }
    if ($parts.Count -gt 1 -and $parts[-1] -match '^h[0-9a-f]{16}$') { $parts = $parts[0..($parts.Count - 2)] }
    $parts = $parts | ForEach-Object {
        $_ -replace '\$LT\$', '<' -replace '\$GT\$', '>' -replace '\$u20\$', ' ' -replace '\$C\$', ',' -replace '\$RF\$', '&' -replace '\$LP\$', '(' -replace '\$RP\$', ')' -replace '\$SP\$', '@' -replace '\.\.', '::' -replace '^_\$', '$'
    }
    return ($parts -join '::')
}

$haveSyms = $false
$exeStamp = $null
if ($Pdb) {
    if (!(Test-Path -LiteralPath $Pdb)) { throw "No such PDB: $Pdb" }
    $pdbDir = Split-Path -Parent (Resolve-Path -LiteralPath $Pdb).Path
    if (!$Exe) { $Exe = @('victory-suspect.exe', 'bogdy.exe') | ForEach-Object { Join-Path $pdbDir $_ } | Where-Object { Test-Path -LiteralPath $_ } | Select-Object -First 1 }
    if (!$Exe) { Write-Warning 'No victory-suspect.exe beside the PDB and no -Exe: our functions stay as RVAs' }
    else {
        # The PDB belongs to the exe by GUID; the run's exe is told apart by its link time and size (the file's note).
        $b = [IO.File]::ReadAllBytes($Exe); $nt = [BitConverter]::ToInt32($b, 0x3C)
        $exeStamp = 'exe_stamp={0:x8} exe_size={1:x}' -f [BitConverter]::ToUInt32($b, $nt + 8), [BitConverter]::ToUInt32($b, $nt + 0x50)
        $err = [ProfileSyms]::Load((Resolve-Path -LiteralPath $Exe).Path, $pdbDir)
        if ($err) { Write-Warning "$err; our functions stay as RVAs" } else { $haveSyms = $true }
    }
} else { Write-Warning 'No -Pdb: our functions stay as RVAs (scripts\build-engine.ps1 keeps victory-suspect.pdb beside victory-suspect.exe).' }
$nameCache = @{}
function Get-OurName([uint32]$rva) {
    if ($nameCache.ContainsKey($rva)) { return $nameCache[$rva] }
    $name = $null
    if ($haveSyms) {
        $raw = [ProfileSyms]::Name($rva)
        if ($raw) { $name = Convert-RustName $raw }
    }
    if (!$name) { $name = '0x{0:x}' -f $rva }
    $nameCache[$rva] = $name
    return $name
}
function Get-OurInline([uint32]$rva) {
    if ($haveSyms) { $r = [ProfileSyms]::Inline($rva); if ($r) { return (Convert-RustName $r) } }
    return (Get-OurName $rva)
}
function Sum-N($items) { $s = [int64]0; foreach ($i in $items) { if ($null -ne $i) { $s += $i.N } }; $s }

# --- the file ------------------------------------------------------------------------------------------------------
$mod = @{}; $cls = @{}; $sym = @{}
$leaf = [System.Collections.Generic.List[object]]::new(); $chain = [System.Collections.Generic.List[object]]::new()
$threads = [System.Collections.Generic.List[object]]::new()
$total = 0; $processCycles = 0; $note = ''
foreach ($line in [IO.File]::ReadLines((Resolve-Path -LiteralPath $Tsv).Path)) {
    if ($line.StartsWith('#')) { $note = $line; continue }
    $f = $line.Split("`t")
    switch -CaseSensitive ($f[0]) {
        'M' { $mod[[int]$f[1]] = [pscustomobject]@{ Kind = $f[2]; Name = $f[3] } }
        'C' { $cls[[int]$f[1]] = $f[2] }
        'S' { $sym["$($f[1]):$($f[2])"] = $f[3] }
        'L' { $leaf.Add([pscustomobject]@{ C = [int]$f[1]; S = $f[2]; M = [int]$f[3]; B = [Convert]::ToUInt32($f[4], 16); N = [int64]$f[5] }) }
        'X' { $chain.Add([pscustomobject]@{ C = [int]$f[1]; S = $f[2]; M = [int]$f[3]; B = [Convert]::ToUInt32($f[4], 16); M1 = [int]$f[5]; B1 = [Convert]::ToUInt32($f[6], 16); M2 = [int]$f[7]; B2 = [Convert]::ToUInt32($f[8], 16); N = [int64]$f[9] }) }
        'T' { $threads.Add([pscustomobject]@{ Tid = [int]$f[1]; C = [int]$f[2]; Run = [int64]$f[3]; Wait = [int64]$f[4]; Sys = [int64]$f[5]; Cycles = [uint64]$f[6] }) }
        'P' { $total = [int64]$f[1]; $processCycles = [uint64]$f[2] }
    }
}
if (!$total) { throw "$Tsv has no samples" }
if ($exeStamp -and $note -match 'exe_stamp=\S+ exe_size=\S+' -and $Matches[0] -ne $exeStamp) {
    Write-Warning "The exe is not the one that ran ($($Matches[0]) in the file, $exeStamp here): the function names would be wrong; our functions stay as RVAs."
    $haveSyms = $false
}
$keep = { param($c) $cls[$c] -like $Class }
$leaf = @($leaf | Where-Object { & $keep $_.C }); $chain = @($chain | Where-Object { & $keep $_.C })
$sel = Sum-N $leaf
if (!$sel) { throw "No samples in classes matching '$Class'" }

function Get-Place([int]$m, [uint32]$b) {
    if ($m -eq 65535) { return '-' }
    $mm = $mod[$m]
    switch ($mm.Kind) {
        'ours' { return Get-OurName $b }
        'dll' { $s = $sym["${m}:$('{0:x}' -f $b)"]; if ($s) { return "$($mm.Name)!$s" } else { return '{0}+0x{1:x}' -f $mm.Name, $b } }
        'title' { return '{0}+0x{1:x}' -f $mm.Name, $b }
        default { return 'anon@0x{0:x}' -f ([uint64]$b -shl 16) }
    }
}
function Show-Table($rows, [string]$title) {
    Write-Output ''
    Write-Output $title
    foreach ($r in $rows) { Write-Output ('  {0,6:N2}%  {1,8}  {2}' -f ($r.Count * 100.0 / $sel), $r.Count, $r.Name) }
}
function Get-Top($groups, [int]$n) {
    $groups | ForEach-Object { [pscustomobject]@{ Count = (Sum-N $_.Group); Name = $_.Name } } | Sort-Object Count -Descending | Select-Object -First $n
}

Write-Output "profile file: $Tsv"
Write-Output $note
$run = Sum-N ($leaf | Where-Object S -eq 'run'); $wait = Sum-N ($leaf | Where-Object S -eq 'wait'); $sys = Sum-N ($leaf | Where-Object S -eq 'sys')
Write-Output ('samples (classes {0}): {1}; running {2:N1}%, waiting {3:N1}%, other system calls {4:N1}%' -f $Class, $sel, (100.0 * $run / $sel), (100.0 * $wait / $sel), (100.0 * $sys / $sel))

# Per class.
$byClass = $leaf | Group-Object { $cls[$_.C] } | ForEach-Object {
    $n = Sum-N $_.Group
    [pscustomobject]@{ Name = $_.Name; N = $n; Run = (Sum-N ($_.Group | Where-Object S -eq 'run')); Wait = (Sum-N ($_.Group | Where-Object S -eq 'wait')) }
} | Sort-Object N -Descending
Write-Output ''
Write-Output 'by thread class (share of samples; the class own run / wait / other):'
foreach ($c in $byClass) { Write-Output ('  {0,6:N2}%  {1,-26} run {2,3:N0}%  wait {3,3:N0}%  sys {4,3:N0}%' -f ($c.N * 100.0 / $sel), $c.Name, (100.0 * $c.Run / $c.N), (100.0 * $c.Wait / $c.N), (100.0 * ($c.N - $c.Run - $c.Wait) / $c.N)) }

# Busiest threads by cycles.
if ($processCycles) {
    Write-Output ''
    Write-Output 'busiest threads (share of the process cycles over the run):'
    foreach ($t in ($threads | Sort-Object Cycles -Descending | Select-Object -First 12)) {
        Write-Output ('  {0,6:N2}%  tid {1,-6} {2,-26} samples run/wait/sys {3}/{4}/{5}' -f (100.0 * $t.Cycles / $processCycles), $t.Tid, $cls[$t.C], $t.Run, $t.Wait, $t.Sys)
    }
}

# Our code: Rust functions.
$ours = $leaf | Where-Object { $mod[$_.M].Kind -eq 'ours' }
if ($ours) {
    Show-Table (Get-Top ($ours | Group-Object { Get-OurName $_.B }) $Top) "OUR CODE, by function (leaf: where the thread was)$(if (!$haveSyms) { ' - RVAs, no symbols' })"
}
if ($ours -and $haveSyms) {
    Show-Table (Get-Top ($ours | Group-Object { '0x{0:x}  {1}' -f $_.B, (Get-OurInline $_.B) }) 25) 'OUR CODE, hottest 16-byte buckets (address, innermost inlined function, source line)'
}
# DLLs (system, driver, ...).
$dll = $leaf | Where-Object { $mod[$_.M].Kind -eq 'dll' -and $_.S -eq 'run' }
if ($dll) { Show-Table (Get-Top ($dll | Group-Object { Get-Place $_.M $_.B }) 15) 'OTHER MODULES running (system DLLs, the driver), by export' }
# The title's code: pages, then the hottest 16-byte buckets.
$title = $leaf | Where-Object { $mod[$_.M].Kind -eq 'title' -and $_.S -eq 'run' }
if ($title) {
    Show-Table (Get-Top ($title | Group-Object { '{0}+0x{1:x}' -f $mod[$_.M].Name, ($_.B -band 0xFFFFF000) }) $Top) 'TITLE CODE, by 4 KiB page (raw RVAs)'
    Show-Table (Get-Top ($title | Group-Object { Get-Place $_.M $_.B }) 15) 'TITLE CODE, hottest 16-byte buckets'
    Show-Table (Get-Top ($title | Group-Object { $cls[$_.C] }) 8) 'TITLE CODE, by thread class'
}

# Waits and call sites: the leaf place with the title's / our places above it.
function Show-Chains([string[]]$states, [string]$title) {
    $rows = $chain | Where-Object { $_.S -in $states }
    if (!$rows) { return }
    $g = $rows | Group-Object { '{0}  {1}  <-  {2}{3}' -f $cls[$_.C], (Get-Place $_.M $_.B), (Get-Place $_.M1 $_.B1), $(if ($_.M2 -ne 65535) { '  <-  ' + (Get-Place $_.M2 $_.B2) }) }
    Show-Table (Get-Top $g $Top) $title
}
Show-Chains @('wait') 'WAITS: class, system call, called from (guessed from the stack: the nearest return addresses in the title or our code)'
Show-Chains @('sys') 'OTHER SYSTEM CALLS: class, call, called from'
Show-Chains @('run') 'RUNNING: class, where, called from'
} finally { if ($Save) { Stop-Transcript | Out-Null } }
