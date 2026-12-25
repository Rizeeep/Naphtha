# VIctory Bogdy V2.7: the checks PLAY_AMD.ps1 and PREPARE_AMD.ps1 both make before anything else (dot-sourced by both;
# a package without this file starts as V2.6 did). Messages only: nothing here changes a setting, and a check that cannot
# tell says nothing. Spanish on a Spanish Windows, else English (as CHECK_DEPS_AMD.ps1).
#
# Exit codes, kept apart from the engine's own (20-25):
# - 31: a 32-bit PowerShell on a 64-bit Windows (issue #139).
# - 32 (V2.8, issue #208): start scripts of different versions in one folder (PLAY_AMD.ps1/PREPARE_AMD.ps1/ENV_AMD.ps1).
# - 0xC000001D (STATUS_ILLEGAL_INSTRUCTION, -1073741795): a processor without x86-64-v3. It is the code V2.6.0's
#   victory-amd.exe ended with on such a processor, the one the launcher (2.0.0 and 2.1.0) already names as a processor
#   that lacks an instruction; a new number would turn that into its generic "ended with an error".
# The launcher keeps only the script's stderr (its console closes with the start): each block goes there too.
Set-StrictMode -Version Latest
# VICTORY-SCRIPT-SET: 2.8.0

$script:BogdyPowerShellExitCode = 31
$script:BogdyCpuExitCode = -1073741795

$script:startLanguage = 'en'
try { if ((Get-Culture).TwoLetterISOLanguageName -eq 'es') { $script:startLanguage = 'es' } } catch { }
function Get-BogdyText([string]$Es, [string]$En) { if ($script:startLanguage -eq 'es') { $Es } else { $En } }

# In red in the console, and on stderr when it goes to a file (the launcher's case; in a console it would show twice).
function Write-BogdyStartBlock([string]$Text) {
    Write-Host $Text -ForegroundColor Red
    try { if ([Console]::IsErrorRedirected) { [Console]::Error.WriteLine($Text) } } catch { }
}

# Issue #139: in a 32-bit PowerShell Windows shows the 32-bit system folder, so the x64 Visual C++ runtime looked
# missing although it was installed (CHECK_DEPS_AMD.ps1 then stopped with the wrong reason).
function Get-BogdyPowerShellBlock([bool]$Is64BitProcess, [bool]$Is64BitSystem, [string]$Pwsh64) {
    if ($Is64BitProcess -or -not $Is64BitSystem) { return $null }
    $have = ''
    if ($Pwsh64) { $have = Get-BogdyText " Ya tienes uno de 64 bits en ${Pwsh64}: abre el juego con ese." " There is a 64-bit one in ${Pwsh64}: start the game with it." }
    Get-BogdyText ("Esta ventana es PowerShell de 32 bits (x86). El juego necesita PowerShell 7 de 64 bits (x64): en uno de 32 bits Windows muestra otra carpeta del sistema y parece que falta el Visual C++ x64 aunque este instalado.$have" +
        ' Instala PowerShell 7 x64 con: winget install --id Microsoft.PowerShell --architecture x64') `
        ("This window is a 32-bit (x86) PowerShell. The game needs the 64-bit (x64) PowerShell 7: in a 32-bit one Windows shows another system folder and the x64 Visual C++ runtime looks missing although it is installed.$have" +
        ' Install PowerShell 7 x64 with: winget install --id Microsoft.PowerShell --architecture x64')
}
# The block for this process, or $null.
function Get-BogdyThisPowerShellBlock {
    $pwsh64 = if ($env:ProgramW6432) { $p = Join-Path $env:ProgramW6432 'PowerShell\7\pwsh.exe'; if (Test-Path -LiteralPath $p -PathType Leaf) { $p } }
    Get-BogdyPowerShellBlock ([Environment]::Is64BitProcess) ([Environment]::Is64BitOperatingSystem) $pwsh64
}

# R11: victory-amd.exe is built for x86-64-v3 (AVX2, BMI1/2, FMA, LZCNT...). On a processor without them it closes at
# once with nothing in any log. Only said when .NET can tell (an older PowerShell: nothing), only for a build that
# carries the marker BUILD_AMD.ps1's x86-64-v3 builds embed (a custom generic build starts as before), and never with
# VICTORY_SKIP_CPU_CHECK=1.
function Get-BogdyMissingCpuFeatures {
    $missing = [System.Collections.Generic.List[string]]::new()
    foreach ($name in 'Avx2', 'Bmi1', 'Bmi2', 'Fma', 'Lzcnt', 'Popcnt') {
        $type = "System.Runtime.Intrinsics.X86.$name" -as [type]
        if ($null -eq $type) { return @() }
        if (-not $type::IsSupported) { $missing.Add($name.ToUpperInvariant()) }
    }
    return @($missing)
}
function Test-BogdyCpuMarker([string]$Path) {
    try { return [Text.Encoding]::GetEncoding(28591).GetString([IO.File]::ReadAllBytes($Path)).Contains('BOGDY-CPU:x86-64-v3;') }
    catch { return $true }
}
function Get-BogdyCpuBlock([string[]]$Missing, [bool]$Marked) {
    if (@($Missing).Count -eq 0 -or -not $Marked) { return $null }
    $list = @($Missing) -join ', '
    Get-BogdyText "Este procesador no tiene instrucciones que victory-amd.exe necesita (faltan: $list). El programa esta hecho para x86-64-v3 (AVX2, BMI1/2, FMA) y se cerraria nada mas empezar sin dejar ningun registro. Hace falta un procesador con AVX2: AMD Ryzen, o Intel Core de 4.a generacion (Haswell) o posterior; muchos Pentium y Celeron no las tienen. Si sabes que tu procesador si las tiene (esta comprobacion se equivoca), define VICTORY_SKIP_CPU_CHECK=1 y vuelve a abrir el juego." `
        "This processor lacks instructions victory-amd.exe needs (missing: $list). The program is built for x86-64-v3 (AVX2, BMI1/2, FMA) and would close at the very start without any log. A processor with AVX2 is needed: AMD Ryzen, or Intel Core 4th generation (Haswell) or newer; many Pentium and Celeron chips lack them. If you know your processor has them (this check is wrong), set VICTORY_SKIP_CPU_CHECK=1 and start the game again."
}
# The block for this processor and $Executable, or $null. The executable is read only when something is missing.
function Get-BogdyThisCpuBlock([string]$Executable) {
    if ("$env:VICTORY_SKIP_CPU_CHECK" -match '^\s*1\s*$') { return $null }
    $missing = @(Get-BogdyMissingCpuFeatures)
    if ($missing.Count -eq 0) { return $null }
    Get-BogdyCpuBlock $missing (Test-BogdyCpuMarker $Executable)
}
