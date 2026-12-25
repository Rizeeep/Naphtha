# VIctory Bogdy AMD beta23: builds victory-amd.exe (bogdy's program) with the `amd` profile
# (fat LTO, one code unit) for a processor target, into build\artifacts\<commit>-<time>\,
# with its SHA-256 and a build-info.json the launcher and the start script read.
param(
    # x86-64-v3 (AVX2/BMI2/FMA) runs on every Ryzen and on Intel since Haswell. znver2 also turns on
    # AMD-only SSE4a, which LLVM may emit, so a znver2 build can fault on Intel processors: keep it for Zen-only tests.
    [ValidateSet('generic','x86-64-v3','znver2')][string]$CpuTarget = 'x86-64-v3',
    # V2.7 profile-guided optimisation (docs\v2.7\PGO.md). None (default): the build as before, byte for byte the same
    # flags. Generate: an instrumented exe (slower; for one training session only, never to be packaged) that writes
    # *.profraw files into build\pgo\<CpuTarget>\raw when the game closes. Use: merges those files with llvm-profdata
    # (rustup component llvm-tools of this toolchain; never installed by this script) into
    # build\pgo\<CpuTarget>\merged.profdata and builds with it. Each mode has a target folder of its own.
    [ValidateSet('None','Generate','Use')][string]$Pgo = 'None',
    # V2.8: the published build compiles debug/trace logging out (feature release-logs, apps\bogdy\Cargo.toml). A build
    # without diagnostics never shows those lines anyway (its log is capped at info), so the log is the same.
    # -KeepDebugLogs builds without it, as V2.7 did.
    [switch]$KeepDebugLogs
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$root = Split-Path -Parent $PSScriptRoot
if (Get-Process victory-amd -ErrorAction SilentlyContinue) { throw 'The game is running: not building.' }
$commit = (& git -C $root rev-parse --short=8 HEAD).Trim()
$dirty = [bool]@(& git -C $root status --porcelain --untracked-files=no).Count
$stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path ([Environment]::GetFolderPath('UserProfile')) '.cargo' }
$rustHome = if ($env:RUSTUP_HOME) { $env:RUSTUP_HOME } else { Join-Path ([Environment]::GetFolderPath('UserProfile')) '.rustup' }
$flags = @('-C', "target-cpu=$CpuTarget",
    '-C', 'link-arg=/PDBALTPATH:VIctoryBogdy.pdb',
    "--remap-path-prefix=$root=/source/victory-bogdy",
    "--remap-path-prefix=$cargoHome=/cargo",
    "--remap-path-prefix=$rustHome=/rustup")
$targetDir = Join-Path $root "target-amd-$CpuTarget"
$outName = "$commit-$CpuTarget-$stamp"
$pgoDir = Join-Path $root "build\pgo\$CpuTarget"
$pgoRaw = Join-Path $pgoDir 'raw'
$pgoData = Join-Path $pgoDir 'merged.profdata'
$pgoInfo = Join-Path $pgoDir 'pgo-info.json'

function Find-BogdyLlvmProfdata {
    # llvm-profdata of the rustup component llvm-tools of the toolchain this repository pins (rust-toolchain.toml): its
    # LLVM is the one rustc writes and reads profiles with. Returns $null when the component is not installed.
    Push-Location $root
    try {
        $sysroot = (& rustc --print sysroot).Trim()
        $hostLine = @(& rustc -vV) | Where-Object { $_ -like 'host:*' } | Select-Object -First 1
    } finally { Pop-Location }
    if (!$sysroot -or !$hostLine) { return $null }
    $hostTriple = ($hostLine -replace '^host:\s*', '').Trim()
    $tool = Join-Path $sysroot "lib\rustlib\$hostTriple\bin\llvm-profdata.exe"
    if (Test-Path -LiteralPath $tool) { return $tool }
    return $null
}

if ($Pgo -eq 'Generate') {
    # Files of an earlier instrumented exe do not match a new one: moved aside, never deleted.
    $stale = @(Get-ChildItem -LiteralPath $pgoRaw -Filter '*.profraw' -File -ErrorAction SilentlyContinue)
    if ($stale.Count) {
        $aside = Join-Path $pgoDir "raw-old-$stamp"
        New-Item -ItemType Directory -Force $aside | Out-Null
        $stale | Move-Item -Destination $aside
        Write-Host "PGO: $($stale.Count) profile file(s) of an earlier instrumented build moved to $aside."
    }
    New-Item -ItemType Directory -Force $pgoRaw | Out-Null
    # The game ends with TerminateProcess (bogdy-hle lifecycle::end), so the profile runtime's write at exit never runs.
    # Continuous mode (%c in LLVM_PROFILE_FILE, see the output below) keeps the counters in the file while the game
    # runs; on windows-msvc it needs runtime counter relocation, built in here (harmless without %c).
    # V2.8: --cfg bogdy_pgo_generate also makes the exe write its profile itself just before it ends
    # (bogdy-hle runtime::flush_pgo_profile), the fallback should continuous mode leave nothing: then drop %c.
    $flags += @('-C', "profile-generate=$pgoRaw", '-C', 'llvm-args=-runtime-counter-relocation', '--cfg', 'bogdy_pgo_generate')
    $targetDir = Join-Path $root "target-amd-$CpuTarget-pgo-generate"
    $outName = "$outName-pgo-generate"
}
elseif ($Pgo -eq 'Use') {
    $raws = @(Get-ChildItem -LiteralPath $pgoRaw -Filter '*.profraw' -File -ErrorAction SilentlyContinue)
    if ($raws.Count) {
        $profdata = Find-BogdyLlvmProfdata
        if (!$profdata) {
            throw ("PGO: llvm-profdata was not found (rustup component llvm-tools of the pinned toolchain). This script installs " +
                "nothing: add it yourself with 'rustup component add llvm-tools' in this repository, then run -Pgo Use again.")
        }
        Write-Host "PGO: merging $($raws.Count) profile file(s) with $profdata"
        & $profdata merge -o $pgoData @($raws.FullName)
        if ($LASTEXITCODE) { throw "PGO: llvm-profdata merge failed ($LASTEXITCODE)" }
    }
    elseif (Test-Path -LiteralPath $pgoData) { Write-Host "PGO: no new profile files; using the merged profile already there ($pgoData)." }
    else { throw "PGO: no profile to use. Build with -Pgo Generate, play one session with that exe, close the game normally, then run -Pgo Use (docs\v2.7\PGO.md)." }
    if (Test-Path -LiteralPath $pgoInfo) {
        $trained = Get-Content -LiteralPath $pgoInfo -Raw | ConvertFrom-Json
        if ($trained.commit -ne $commit) {
            Write-Warning "PGO: the profile was trained on commit $($trained.commit), this build is $commit. Code changed since is optimised without profile data (rustc warns per function)."
        }
    }
    $flags += @('-C', "profile-use=$pgoData")
    $targetDir = Join-Path $root "target-amd-$CpuTarget-pgo-use"
    $outName = "$outName-pgo-use"
}
$out = Join-Path $root "build\artifacts\$outName"
New-Item -ItemType Directory -Force $out | Out-Null
$saved = @{ T = $env:CARGO_TARGET_DIR; F = $env:CARGO_ENCODED_RUSTFLAGS; R = $env:RUSTFLAGS }
try {
    $env:CARGO_TARGET_DIR = $targetDir
    $env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]0x1f
    $env:RUSTFLAGS = $null
    # env!("CARGO_MANIFEST_DIR") is not touched by --remap-path-prefix: bogdy-core takes this neutral folder instead.
    $env:BOGDY_SOURCE_ROOT = '/source/victory-bogdy/crates/bogdy-core'
    Push-Location $root
    $features = @(if (!$KeepDebugLogs) { '--features', 'release-logs' })
    & cargo build --profile amd --locked -p bogdy @features 2>&1 | Tee-Object -FilePath (Join-Path $out 'build.log')
    if ($LASTEXITCODE) { throw "cargo build failed ($LASTEXITCODE)" }
} finally {
    Pop-Location
    $env:CARGO_TARGET_DIR = $saved.T; $env:CARGO_ENCODED_RUSTFLAGS = $saved.F; $env:RUSTFLAGS = $saved.R
    $env:BOGDY_SOURCE_ROOT = $null
}
$built = Join-Path $targetDir 'amd\bogdy.exe'
$exe = Join-Path $out 'victory-amd.exe'
Copy-Item -LiteralPath $built -Destination $exe
# The debug symbols of this exact exe (the link names it VIctoryBogdy.pdb): PROFILE_REPORT.ps1 resolves a BOGDY_PROFILE
# run's addresses to Rust function names with them. Not part of the package (PACKAGE_AMD.ps1 copies named files).
$pdb = [IO.Path]::ChangeExtension($built, '.pdb')
if (Test-Path -LiteralPath $pdb) { Copy-Item -LiteralPath $pdb -Destination (Join-Path $out 'VIctoryBogdy.pdb') } else { Write-Warning "No ${pdb}: a profile run of this build cannot name its functions." }
# build.rs compiles the replacement shaders into <repo>\target\shader-replace whatever the target folder.
Copy-Item -Recurse -LiteralPath (Join-Path $root 'target\shader-replace') -Destination (Join-Path $out 'shader-replace')
Copy-Item -Recurse -LiteralPath (Join-Path $root 'target\shader-replace-amd') -Destination (Join-Path $out 'shader-replace-amd')
$sha = (Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash.ToLowerInvariant()
$info = [ordered]@{ commit = $commit; dirty = $dirty; cpuTarget = $CpuTarget; profile = 'amd'; sha256 = $sha; built = (Get-Date).ToString('o') }
# Only a PGO build says so (a build without -Pgo writes the same build-info.json as before).
if ($Pgo -ne 'None') { $info['pgo'] = $Pgo.ToLowerInvariant() }
$info | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $out 'build-info.json') -Encoding utf8
"$sha  victory-amd.exe" | Set-Content -LiteralPath (Join-Path $out 'SHA256.txt') -Encoding ascii
if ($Pgo -eq 'Generate') {
    [ordered]@{ commit = $commit; dirty = $dirty; cpuTarget = $CpuTarget; sha256 = $sha; built = (Get-Date).ToString('o') } |
        ConvertTo-Json | Set-Content -LiteralPath $pgoInfo -Encoding utf8
    Write-Warning "PGO: instrumented exe (slower, larger). Never package or publish it. Training: in the PowerShell that starts the game set LLVM_PROFILE_FILE as below (continuous mode; without it the game's TerminateProcess leaves no profile), play ONE normal session with PLAY_AMD.ps1 -Executable <this exe>, close the game, check that $pgoRaw holds a .profraw of some MB, then run BUILD_AMD.ps1 -Pgo Use (docs\v2.7\PGO.md)."
    Write-Output "PGO_RAW=$pgoRaw"
    Write-Output "PGO_ENV=`$env:LLVM_PROFILE_FILE = '$(Join-Path $pgoRaw 'victory-%p%c.profraw')'"
}
Write-Output "BUILT=$out"
Write-Output "SHA256=$sha"
