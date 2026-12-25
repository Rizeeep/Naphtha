[CmdletBinding()]
# VIctory Bogdy V2.6: makes the release ZIP that plays without the launcher ("extract and double-click"),
# from a BUILD_AMD.ps1 artifact folder. Adds, checked against pinned SHA-256s, the runtime files:
# D3D12\D3D12Core.dll (DirectX Agility SDK 1.620.2), the three fsr\ DLLs (AMD FidelityFX SDK 2.4.0),
# the three xess\ DLLs (Intel XeSS SDK 3.0.2) and SDL3.dll, with their licences (packaging\licenses),
# and the double-click starts JUGAR.cmd / PLAY.cmd / PREPARAR.cmd (scripts\START_PACKAGE.cmd).
# Ships no build or publish scripts and no debug layer. Writes <OutDirectory>\package\, the ZIP and
# SHA256SUMS.txt. It builds nothing and publishes nothing.
param(
    # A BUILD_AMD.ps1 output folder: victory-amd.exe, build-info.json, shader-replace\, shader-replace-amd\.
    [Parameter(Mandatory)][string]$Artifact,
    [Parameter(Mandatory)][ValidatePattern('^\d+\.\d+\.\d+(-[0-9A-Za-z.]+)?$')][string]$Version,
    # A folder holding D3D12\D3D12Core.dll and fsr\*.dll (e.g. backups\v2.0.0-runtime-dlls-1809); xess\*.dll
    # from there or from references\intel-xess-3.0.2\sdk\bin.
    [string]$RuntimeDlls = $env:VICTORY_RUNTIME_DLLS,
    # The verified SDL3.dll (3.4.22); its licence is packaging\licenses\SDL3-LICENSE.txt unless given.
    [Parameter(Mandatory)][string]$Sdl3Dll,
    [string]$Sdl3License,
    # Optional Bogdy Menu build: a folder with mods\ (and its own licenses\ notes).
    [string]$MenuDirectory,
    # Optional: a folder of digest tables (*.vsd) written by this same victory-amd.exe with
    # `prepare-shaders --digests`, shipped as shader-digests\ so an update keeps unchanged translations.
    [string]$ShaderDigests,
    [string]$OutDirectory,
    # A sane upper bound: the package is the program, ~330 shaders and a few dozen other files.
    [ValidateRange(50, 5000)][int]$MaxFiles = 800,
    [switch]$Force
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$root = Split-Path -Parent $PSScriptRoot

# Pinned: the same bytes as Microsoft's NuGet package and AMD's SDK tag (checked 2026-12-11).
$pinned = [ordered]@{
    'D3D12\D3D12Core.dll' = '70a6d47d335b4a15180544c01a35b84474522a369dc582d85fe057313a3aeaa0'
    'fsr\amd_fidelityfx_loader_dx12.dll' = 'e2191d3c0828be45eb8affd4e3ec0378f2293adc345b772a7170edcf3b021ecb'
    'fsr\amd_fidelityfx_upscaler_dx12.dll' = 'aad4fccccb29084a655f9a4f9f613bd22c8c03fb4a0f8840148cc6543b4ccace'
    'fsr\amd_fidelityfx_framegeneration_dx12.dll' = 'e6843252f58b0341a0d80f6a20bc0d840643ee95bc48c22cac08745344577bb6'
    # Intel XeSS SDK 3.0.2 (the launcher's XeSS frame generation loads them from xess\ beside the program).
    'xess\libxess.dll' = '251659dd84a3e84de67c886a4186e01f3eca49b00641906fe38bb6b807e5d5b7'
    'xess\libxess_fg.dll' = 'ec5e0c65e075570c6ede72618bb666d0be0c2e10b2ea9762c0fe8cb8e375ab27'
    'xess\libxell.dll' = 'd2030dcd694fda8f2ec7e044b13e6db8f0b56d4ba9113a5efad334e3f3ded8c7'
    'SDL3.dll' = '6cffcf8abea2d0368ac7685e1e9bdf02a4f8d02bc33f623801f5898de70c9aa1'
}

function Get-Sha256([string]$Path) { (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant() }
$playerScripts = 'PLAY_AMD.ps1', 'PREPARE_AMD.ps1', 'ENV_AMD.ps1', 'engine-switches.txt', 'CHECK_DEPS_AMD.ps1', 'START_CHECKS_AMD.ps1', 'START_PACKAGE.cmd', 'START_DEPS_PS51.ps1'
$notShipped = 'd3d12SDKLayers.dll', 'd3dconfig.exe', 'publish-mirror.ps1', 'build-release.ps1', 'bogdy-setup.nsi', 'BUILD_AMD.ps1', 'PACKAGE_AMD.ps1', 'PACKAGE_RELEASE_AMD.ps1', 'check.ps1'
function Assert-File([string]$Path) { if (!(Test-Path -LiteralPath $Path -PathType Leaf)) { throw "Missing: $Path" } }

$exe = Join-Path $Artifact 'victory-amd.exe'
$info = Join-Path $Artifact 'build-info.json'
# The engine loads shader-replace-amd\ on AMD and shader-replace\ on other cards (shader_replace.rs folder()).
$shaderSets = 'shader-replace', 'shader-replace-amd'
$packaging = Join-Path $root 'packaging'
if ([string]::IsNullOrWhiteSpace($Sdl3License)) { $Sdl3License = Join-Path $packaging 'licenses\SDL3-LICENSE.txt' }
Assert-File $exe; Assert-File $info; Assert-File $Sdl3Dll; Assert-File $Sdl3License
foreach ($set in $shaderSets) { if (!(Test-Path -LiteralPath (Join-Path $Artifact $set) -PathType Container)) { throw "Missing: $(Join-Path $Artifact $set)" } }
if ([string]::IsNullOrWhiteSpace($RuntimeDlls)) { throw 'No -RuntimeDlls (or VICTORY_RUNTIME_DLLS) folder.' }
$build = Get-Content -LiteralPath $info -Raw | ConvertFrom-Json
if ($build.sha256 -ne (Get-Sha256 $exe)) { throw 'victory-amd.exe does not match its build-info.json' }
if ($build.dirty) { Write-Warning 'The build was made from a tree with uncommitted changes.' }

if ([string]::IsNullOrWhiteSpace($OutDirectory)) { $OutDirectory = Join-Path $root "build\package\v$Version" }
$package = Join-Path $OutDirectory 'package'
if (Test-Path -LiteralPath $package) {
    if (!$Force) { throw "$package exists (use -Force to make it again)" }
    Remove-Item -LiteralPath $package -Recurse -Force
}
New-Item -ItemType Directory -Force (Join-Path $package 'scripts'), (Join-Path $package 'D3D12'), (Join-Path $package 'fsr'), (Join-Path $package 'xess') | Out-Null

Copy-Item -LiteralPath $exe, $info -Destination $package
foreach ($set in $shaderSets) { Copy-Item -LiteralPath (Join-Path $Artifact $set) -Destination (Join-Path $package $set) -Recurse }
Copy-Item -LiteralPath $Sdl3Dll -Destination (Join-Path $package 'SDL3.dll')
Copy-Item -LiteralPath $Sdl3License -Destination (Join-Path $package 'SDL3-LICENSE.txt')
foreach ($rel in $pinned.Keys | Where-Object { $_ -ne 'SDL3.dll' }) {
    $from = Join-Path $RuntimeDlls $rel
    if ($rel -like 'xess\*' -and !(Test-Path -LiteralPath $from)) { $from = Join-Path $root "..\..\references\intel-xess-3.0.2\sdk\bin\$(Split-Path -Leaf $rel)" }
    Assert-File $from
    Copy-Item -LiteralPath $from -Destination (Join-Path $package $rel)
}
foreach ($rel in $pinned.Keys) {
    $sha = Get-Sha256 (Join-Path $package $rel)
    if ($sha -ne $pinned[$rel]) { throw "$rel SHA-256 $sha is not the pinned $($pinned[$rel])" }
}
# Only what a player runs: the start scripts and what they load. No build/publish scripts, no tests.
foreach ($name in $playerScripts) { Assert-File (Join-Path $PSScriptRoot $name); Copy-Item -LiteralPath (Join-Path $PSScriptRoot $name) -Destination (Join-Path $package 'scripts') }
# Linux (Proton, experimental): the shell scripts beside scripts\. A shell script with CRLF does not run.
New-Item -ItemType Directory -Force (Join-Path $package 'linux') | Out-Null
foreach ($name in 'play.sh', 'setup.sh', 'common.sh', 'env_amd.sh', 'README.md') {
    $from = Join-Path $root "linux\$name"
    Assert-File $from
    if ($name -like '*.sh' -and [IO.File]::ReadAllText($from).Contains("`r")) { throw "linux\$name has CRLF line endings" }
    Copy-Item -LiteralPath $from -Destination (Join-Path $package 'linux')
}
# The first start's settings file, when this release has one.
$defaults = Join-Path $PSScriptRoot 'default-settings.ini'
if (Test-Path -LiteralPath $defaults -PathType Leaf) { Copy-Item -LiteralPath $defaults -Destination (Join-Path $package 'scripts') }
# V3.0: the settings schema (docs/settings-v3.md). The launcher builds its page from it and takes its
# presence as the sign of a one-source engine; the engine writes the same file beside settings.ini.
$schema = Join-Path $PSScriptRoot 'settings.schema.json'
Assert-File $schema
Copy-Item -LiteralPath $schema -Destination (Join-Path $package 'scripts')
# THIRD_PARTY_NOTICES.txt: the MIT/BSD/Zlib notices of what is compiled into the program (MAKE_THIRD_PARTY_NOTICES.ps1).
Assert-File (Join-Path $root 'THIRD_PARTY_NOTICES.txt')
Copy-Item -LiteralPath (Join-Path $root 'LICENSE'), (Join-Path $root 'NOTICE.md'), (Join-Path $root 'THIRD_PARTY_NOTICES.txt') -Destination $package
foreach ($name in 'README.md', 'JUGAR.cmd', 'PLAY.cmd', 'PREPARAR.cmd') {
    Assert-File (Join-Path $packaging $name); Copy-Item -LiteralPath (Join-Path $packaging $name) -Destination $package
}
Copy-Item -LiteralPath (Join-Path $packaging 'licenses') -Destination (Join-Path $package 'licenses') -Recurse
if ($ShaderDigests) {
    $tables = @(Get-ChildItem -LiteralPath $ShaderDigests -Filter '*.vsd' -File)
    if (!$tables.Count) { throw "No *.vsd digest table in $ShaderDigests" }
    New-Item -ItemType Directory -Force (Join-Path $package 'shader-digests') | Out-Null
    $tables | Copy-Item -Destination (Join-Path $package 'shader-digests')
}
if ($MenuDirectory) {
    $mods = Join-Path $MenuDirectory 'mods'
    if (!(Test-Path -LiteralPath $mods -PathType Container)) { throw "Missing: $mods" }
    Copy-Item -LiteralPath $mods -Destination (Join-Path $package 'mods') -Recurse
    # V3.1 Deluxe: the menu's theme of this release and its pictures, beside the menu's own. The engine names it in
    # settings.ini only for a player who has no look yet (apps\bogdy\src\menu_theme.rs); no settings.ini is shipped.
    $menuThemes = Join-Path $package 'mods\BogdyMenu\themes'
    if (!(Test-Path -LiteralPath $menuThemes -PathType Container)) { throw "The menu has no themes folder: $(Join-Path $mods 'BogdyMenu\themes')" }
    Get-ChildItem -LiteralPath (Join-Path $packaging 'bogdy-menu-theme') | Copy-Item -Destination $menuThemes -Recurse
    foreach ($name in 'victory_deluxe.ini', 'victory_deluxe\banner.jpg', 'victory_deluxe\logo.png', 'victory_deluxe\select.png') { Assert-File (Join-Path $menuThemes $name) }
    if (Test-Path -LiteralPath (Join-Path $package 'mods\BogdyMenu\settings.ini')) { throw 'mods\BogdyMenu\settings.ini must not ship: it would replace the player''s.' }
    $menuLicences = Join-Path $MenuDirectory 'licenses'
    if (Test-Path -LiteralPath $menuLicences -PathType Container) {
        Get-ChildItem -LiteralPath $menuLicences -File | Where-Object { !(Test-Path -LiteralPath (Join-Path $package "licenses\$($_.Name)")) } |
            Copy-Item -Destination (Join-Path $package 'licenses')
    }
}
# Checks: nothing that must not ship, and every licence file THIRD-PARTY.txt names is in the package.
$files = @(Get-ChildItem -LiteralPath $package -Recurse -File)
$banned = $files | Where-Object { $_.Name -in $notShipped -or $_.FullName -match '\\scripts\\tests\\' }
if ($banned) { throw "Must not ship: $(($banned | ForEach-Object Name) -join ', ')" }
if ($files.Count -gt $MaxFiles) { throw "$($files.Count) files in the package (more than -MaxFiles $MaxFiles)" }
$thirdParty = Get-Content -LiteralPath (Join-Path $package 'licenses\THIRD-PARTY.txt') -Raw
foreach ($m in [regex]::Matches($thirdParty, '[A-Za-z0-9.-]+-(?:LICENSE|license|NOTICE)\.(?:txt|md)|VCRedist-NOTICE\.txt')) {
    if ($m.Value -like 'BogdyMenu-*' -and !$MenuDirectory) { continue }
    if (!(Test-Path -LiteralPath (Join-Path $package "licenses\$($m.Value)"))) { throw "THIRD-PARTY.txt names licenses\$($m.Value), not in the package" }
}
Write-Output "FILES=$($files.Count)"
$zipName = "victory-bogdy-v$Version-windows-x64-$($build.cpuTarget).zip"
$zip = Join-Path $OutDirectory $zipName
if (Test-Path -LiteralPath $zip) { Remove-Item -LiteralPath $zip -Force }
Add-Type -AssemblyName System.IO.Compression.FileSystem
[IO.Compression.ZipFile]::CreateFromDirectory($package, $zip, [IO.Compression.CompressionLevel]::Optimal, $false)
$zipSha = Get-Sha256 $zip
$exeSha = Get-Sha256 (Join-Path $package 'victory-amd.exe')
"$zipSha  $zipName`n$exeSha  victory-amd.exe" | Set-Content -LiteralPath (Join-Path $OutDirectory 'SHA256SUMS.txt') -Encoding ascii
Write-Output "PACKAGE=$package"
Write-Output "ZIP=$zip"
Write-Output "SHA256=$zipSha"
