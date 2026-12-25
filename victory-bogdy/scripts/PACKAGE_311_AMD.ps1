[CmdletBinding()]
# VIctory Bogdy 3.1.1 Deluxe: the release package (ZIP), as V3.1.0's was made (PACKAGE_AMD.ps1 with Bogdy Menu 1.1.0),
# with a gate that stops on anything that must not go out. It builds no program and publishes nothing.
#
#   pwsh scripts\PACKAGE_311_AMD.ps1 -Artifact build\artifacts\<folder> -RuntimeDlls <folder with D3D12\ fsr\ xess\ SDL3.dll> `
#        -MenuZip <BogdyMenu-1.1.0-victory.zip> -OutDirectory <new folder>
#   pwsh scripts\PACKAGE_311_AMD.ps1 -CheckOnly <that folder>     looks again at a finished package; writes nothing
#
# The gate: version 3.1.1 wherever it is shown or compared; a clean tree; a program built from this commit (later commits may
# only touch CHANGELOG.md, README.md, docs\ and the start scripts, scripts\ and linux\: the program holds none of them,
# its tests alone read some); the right Bogdy Menu files and no other mod;
# every shader folder and file the sources ask for; no personal path and no e-mail of ours; the ZIP equal to the folder.
param(
    [string]$Artifact,
    [string]$RuntimeDlls,
    [string]$MenuZip,
    [string]$OutDirectory,
    [string]$CheckOnly,
    # The branch or commit of the last published source: the e-mails already in its third-party notices are their authors'.
    [string]$PublishedSource = 'src/engine-v3.1.0'
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$root = Split-Path -Parent $PSScriptRoot
$version = '3.1.1'
$shown = 'VIctory Bogdy 3.1.1 Deluxe'
# Bogdy Menu 1.1.0, the build that shipped with V3.1.0.
$menuFiles = [ordered]@{
    'mods/BogdyMenu.asi' = 'e298c76c50aca30689ae9f823b27779261acec43b4de0dcd779548f8e5bf2d61'
    'mods/ViceHook.dll'  = 'ea74e546445708fda0ff6e2e033a631b95e57891275e1d9d680488c04504acde'
}
$latin = [Text.Encoding]::Latin1
$problems = [System.Collections.Generic.List[string]]::new()
function Add-Problem([string]$Text) { $problems.Add($Text) }
function Get-Sha([string]$Path) { (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant() }
function Get-Source([string]$Path) { [IO.File]::ReadAllText((Join-Path $root $Path)) }
function Stop-OnProblem([string]$Step) {
    if (!$problems.Count) { Write-Output "OK    $Step"; return }
    $problems | Sort-Object -Unique | ForEach-Object { Write-Output "FAIL  $_" }
    throw "$Step`: $($problems.Count) problem(s); no package goes out"
}

function Test-Source {
    $dirty = @(& git -C $root status --porcelain)
    if ($LASTEXITCODE) { Add-Problem 'git status failed' }
    if ($dirty.Count) { Add-Problem "the tree has $($dirty.Count) uncommitted change(s): $($dirty | Select-Object -First 3)" }
    foreach ($want in @(
            , @('crates/bogdy-hle/src/settings/source.rs', "ENGINE_LINE: &str = `"$version`"")
            , @('scripts/settings.schema.json', "`"engine`": `"$version`"")
            , @('scripts/PLAY_AMD.ps1', "# $shown`:")
            , @('scripts/PLAY_AMD.ps1', '(3.1.1 Deluxe)')
            , @('crates/bogdy-hle/src/discord_presence.ps1', "state='$shown'")
            , @('packaging/README.md', "# $shown"))) {
        if (!(Get-Source $want[0]).Contains($want[1])) { Add-Problem "$($want[0]) does not say: $($want[1])" }
    }
    # The panels and the start picture say the decided name, not "3.1 DELUXE".
    $old = @(& git -C $root grep -nIi -E '"(V?3\.1|3\.1\.0) deluxe"' -- crates apps locales)
    foreach ($line in $old) { Add-Problem "an older name is still shown: $($line.Substring(0, [Math]::Min(120, $line.Length)))" }
}

function Test-Build([string]$Folder) {
    $info = Get-Content -LiteralPath (Join-Path $Folder 'build-info.json') -Raw | ConvertFrom-Json
    if ($info.dirty) { Add-Problem 'the program was built from a tree with uncommitted changes' }
    if ($info.cpuTarget -ne 'x86-64-v3') { Add-Problem "the program is built for $($info.cpuTarget), not x86-64-v3" }
    if ($info.sha256 -ne (Get-Sha (Join-Path $Folder 'victory-amd.exe'))) { Add-Problem 'victory-amd.exe is not the one of its build-info.json' }
    & git -C $root merge-base --is-ancestor $info.commit HEAD 2>$null
    if ($LASTEXITCODE) { Add-Problem "the program's commit $($info.commit) is not in this branch" }
    else {
        $since = @(& git -C $root diff --name-only $info.commit HEAD | Where-Object { $_ -notmatch '^(CHANGELOG\.md|README\.md|docs/.*|scripts/.*|linux/.*)$' })
        if ($since.Count) { Add-Problem "changed since the program was built ($($info.commit)): $($since | Select-Object -First 5)" }
    }
    $text = $latin.GetString([IO.File]::ReadAllBytes((Join-Path $Folder 'victory-amd.exe')))
    if (!$text.Contains($shown)) { Add-Problem "victory-amd.exe does not say '$shown': built before the version change?" }
    if ($text.Contains("state='VIctory Bogdy V")) { Add-Problem 'victory-amd.exe still carries an older version text' }
}

# What apps\bogdy\build.rs makes out of shaders\, read from its own tables.
function Get-ExpectedShader {
    $build = Get-Source 'apps/bogdy/build.rs'
    function Read-Table([string]$Name) {
        $m = [regex]::Match($build, "(?s)const $Name\s*:[^=]*=\s*\[(.*?)\];")
        if (!$m.Success) { throw "apps\bogdy\build.rs has no table $Name any more: bring this gate up to date" }
        $m.Groups[1].Value
    }
    $variants = @([regex]::Matches((Read-Table 'AMD_VARIANTS'), '\("([^"]+)",\s*&\[([^\]]*)\]\)') | ForEach-Object {
            [pscustomobject]@{ Folder = $_.Groups[1].Value; Defines = @([regex]::Matches($_.Groups[2].Value, '"([^"]+)"') | ForEach-Object { $_.Groups[1].Value }) } })
    $added = @([regex]::Matches((Read-Table 'AMD_ADDED_SETS'), '"([^"]+)"') | ForEach-Object { $_.Groups[1].Value })
    $forms = @(if ($build.Contains('const AMD_ADDED_FORMS')) { [regex]::Matches((Read-Table 'AMD_ADDED_FORMS'), '\("([^"]+)",\s*"([^"]+)"') | ForEach-Object { , @($_.Groups[1].Value, $_.Groups[2].Value) } })
    if (!$variants.Count -or !$added.Count) { throw 'cannot read the shader tables of apps\bogdy\build.rs' }
    foreach ($set in @(, @('replace', 'shader-replace')) + @(, @('replace-amd', 'shader-replace-amd'))) {
        foreach ($f in Get-ChildItem -LiteralPath (Join-Path $root "shaders\$($set[0])") -File) {
            if ($f.Extension -in '.views', '.interface') { "$($set[1])/$($f.Name)"; continue }
            if ($f.Extension -ne '.hlsl') { continue }
            "$($set[1])/$($f.BaseName).dxil"
            if ($f.BaseName -eq '191ecaed66eea3b1.compute') { "$($set[1])/nvidia-od/$($f.BaseName).dxil" }
            if ($set[0] -ne 'replace-amd') { continue }
            $text = [IO.File]::ReadAllText($f.FullName)
            foreach ($v in $variants) { if (!@($v.Defines | Where-Object { !$text.Contains($_) }).Count) { "$($set[1])/$($v.Folder)/$($f.BaseName).dxil" } }
        }
    }
    foreach ($a in $added) {
        foreach ($f in Get-ChildItem -LiteralPath (Join-Path $root "shaders\replace-amd-$a") -Filter *.hlsl -File) {
            "shader-replace-amd/$a/$($f.BaseName).dxil"
            foreach ($form in $forms) { if ($form[0] -eq $a) { "shader-replace-amd/$($form[1])/$($f.BaseName).dxil" } }
        }
    }
}

function Test-Shader([string]$Folder) {
    $want = @(Get-ExpectedShader)
    $have = @(foreach ($s in 'shader-replace', 'shader-replace-amd') {
            $d = Join-Path $Folder $s
            if (Test-Path -LiteralPath $d) { Get-ChildItem -LiteralPath $d -Recurse -File | ForEach-Object { if (!$_.Length) { Add-Problem "empty shader: $($_.Name)" }; $_.FullName.Substring($Folder.TrimEnd('\').Length + 1).Replace('\', '/') } }
        })
    foreach ($g in $want | Where-Object { $_ -notin $have } | Group-Object { Split-Path $_ -Parent }) { Add-Problem "shader folder $($g.Name.Replace('\', '/')): $($g.Count) file(s) missing, e.g. $(Split-Path $g.Group[0] -Leaf)" }
    foreach ($g in $have | Where-Object { $_ -notin $want } | Group-Object { Split-Path $_ -Parent }) { Add-Problem "shader folder $($g.Name.Replace('\', '/')): $($g.Count) file(s) no source asks for, e.g. $(Split-Path $g.Group[0] -Leaf)" }
    Write-Output "      shaders: $($have.Count) files, $($want.Count) expected"
}

function Test-Menu([string]$Folder) {
    foreach ($f in $menuFiles.Keys) {
        $path = Join-Path $Folder $f
        if (!(Test-Path -LiteralPath $path)) { Add-Problem "missing $f"; continue }
        $sha = Get-Sha $path
        if ($sha -ne $menuFiles[$f]) { Add-Problem "wrong menu file: $f is $($sha.Substring(0, 16)), Bogdy Menu 1.1.0's is $($menuFiles[$f].Substring(0, 16))" }
    }
    # Nothing else that the game would load (a test plug-in such as the rounds' one).
    $mods = Join-Path $Folder 'mods'
    if (Test-Path -LiteralPath $mods) {
        foreach ($f in Get-ChildItem -LiteralPath $mods -Recurse -File | Where-Object { $_.Extension -in '.asi', '.dll', '.exe' -and $_.Name -notin 'BogdyMenu.asi', 'ViceHook.dll' }) { Add-Problem "a mod that must not ship: $($f.Name)" }
    }
}

function Test-Personal([string]$Folder) {
    $paths = [regex]'(?i)([A-Z]:[\\/]+Users[\\/]+(?!Public\b|Default\b|user\b|username\b|you\b|name\b|\.\.|<|%|\$|\{)[^\\/\s"''`<>|]{2,}|[A-Z]:[\\/]+(vbuild|vb-pub|GTA 6[\\/]+(VIctory|GTA6)))'
    $mail = [regex]'[A-Za-z0-9._%+-]{2,64}@[A-Za-z0-9-]+(\.[A-Za-z0-9-]+)*\.[A-Za-z]{2,12}'
    $okMail = '(?i)(@victory-bogdy\.invalid|@example\.(com|org)|noreply|@localhost|@source\.word|@eyefind\.info)$'
    $me = [Environment]::UserName; $pc = [Environment]::MachineName
    # Third-party notices name their authors, e-mail included: those of the last published source are known.
    $known = @(foreach ($f in 'THIRD_PARTY_NOTICES.txt', 'NOTICE.md') { $mail.Matches((@(& git -C $root show "$PublishedSource`:$f" 2>$null) -join "`n")) | ForEach-Object Value }) | Sort-Object -Unique
    foreach ($f in Get-ChildItem -LiteralPath $Folder -Recurse -File) {
        $rel = $f.FullName.Substring($Folder.TrimEnd('\').Length + 1).Replace('\', '/')
        $vendor = $rel -match '^(D3D12|fsr|xess)/' -or $rel -eq 'SDL3.dll'
        if ($vendor) { continue }   # pinned by SHA-256 in PACKAGE_AMD.ps1
        $bytes = [IO.File]::ReadAllBytes($f.FullName)
        foreach ($text in $latin.GetString($bytes), $(if ($f.Extension -in '.exe', '.dll', '.asi') { [Text.Encoding]::Unicode.GetString($bytes) } else { '' })) {
            foreach ($m in $paths.Matches($text)) { Add-Problem "personal path in ${rel}: $($m.Value.Substring(0, [Math]::Min(24, $m.Value.Length)))..." }
            foreach ($n in $me, $pc) { if ($n.Length -ge 3 -and ($text -match "(?i)[\\/]$([regex]::Escape($n))[\\/]")) { Add-Problem "the user's or the PC's name as a folder in $rel" } }
            if ($rel -match '^licenses/|^SDL3-LICENSE\.txt$|\.dxil$|\.png$') { continue }
            # The address itself is never printed.
            $bad = @($mail.Matches($text) | ForEach-Object Value | Where-Object { $_ -notmatch $okMail -and $_ -notin $known } | Sort-Object -Unique)
            if ($bad.Count) { Add-Problem "$($bad.Count) e-mail address(es) in $rel" }
        }
    }
}

function Test-Package([string]$Folder) {
    $schema = Get-Content -LiteralPath (Join-Path $Folder 'scripts\settings.schema.json') -Raw | ConvertFrom-Json
    if ($schema.engine -ne $version) { Add-Problem "scripts/settings.schema.json is for engine $($schema.engine)" }
    foreach ($f in Get-ChildItem -LiteralPath (Join-Path $Folder 'scripts') -File) {
        $from = Join-Path $PSScriptRoot $f.Name
        if (!(Test-Path -LiteralPath $from) -or (Get-Sha $from) -ne (Get-Sha $f.FullName)) { Add-Problem "scripts/$($f.Name) is not the one of this tree" }
    }
    if (!(Get-Content -LiteralPath (Join-Path $Folder 'README.md') -Raw).Contains("# $shown")) { Add-Problem "README.md does not say '$shown'" }
    foreach ($f in 'LICENSE', 'NOTICE.md', 'THIRD_PARTY_NOTICES.txt', 'JUGAR.cmd', 'PLAY.cmd', 'PREPARAR.cmd', 'SDL3.dll', 'D3D12/D3D12Core.dll', 'linux/play.sh') { if (!(Test-Path -LiteralPath (Join-Path $Folder $f))) { Add-Problem "missing $f" } }
    # Left behind by a played copy.
    foreach ($f in Get-ChildItem -LiteralPath $Folder -Recurse -Force -File | Where-Object { $_.Name -match '\.(log|dmp|pdb|bak)$|^game-folder\.txt$|^settings\.ini$|^\.victory-' }) { Add-Problem "a leftover that must not ship: $($f.Name)" }
}

function Test-Zip([string]$Folder, [string]$Zip) {
    if ((Split-Path $Zip -Leaf) -ne "victory-bogdy-v$version-windows-x64-x86-64-v3.zip") { Add-Problem "the ZIP is called $(Split-Path $Zip -Leaf)" }
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $archive = [IO.Compression.ZipFile]::OpenRead($Zip)
    try {
        $seen = @{}
        foreach ($e in $archive.Entries | Where-Object Name) {
            $rel = $e.FullName.Replace('\', '/'); $seen[$rel] = $true
            $file = Join-Path $Folder $rel
            $s = $e.Open(); try { $sha = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($s)).ToLowerInvariant() } finally { $s.Dispose() }
            if (!(Test-Path -LiteralPath $file) -or (Get-Sha $file) -ne $sha) { Add-Problem "the ZIP's $rel is not the package's" }
        }
        foreach ($f in Get-ChildItem -LiteralPath $Folder -Recurse -Force -File) { if (!$seen.ContainsKey($f.FullName.Substring($Folder.TrimEnd('\').Length + 1).Replace('\', '/'))) { Add-Problem "not in the ZIP: $($f.Name)" } }
    } finally { $archive.Dispose() }
}

function Test-Everything([string]$Folder, [string]$Zip) {
    Test-Build $Folder; Test-Shader $Folder; Test-Menu $Folder; Test-Personal $Folder; Test-Package $Folder; Test-Zip $Folder $Zip
}

if ($CheckOnly) {
    $CheckOnly = (Resolve-Path -LiteralPath $CheckOnly).Path
    $zips = @(Get-ChildItem -LiteralPath $CheckOnly -Filter '*.zip' -File)
    if ($zips.Count -ne 1) { throw "$CheckOnly must hold package\ and one ZIP" }
    Test-Source
    Test-Everything (Join-Path $CheckOnly 'package') $zips[0].FullName
    $sums = Get-Content -LiteralPath (Join-Path $CheckOnly 'SHA256SUMS.txt') -Raw
    if (!$sums.Contains((Get-Sha $zips[0].FullName))) { Add-Problem 'SHA256SUMS.txt is not of this ZIP' }
    Stop-OnProblem "gate of $($zips[0].Name)"
    return
}

foreach ($p in 'Artifact', 'RuntimeDlls', 'MenuZip', 'OutDirectory') { if (!(Get-Variable $p -ValueOnly)) { throw "-$p is needed" } }
if (Test-Path -LiteralPath $OutDirectory) { throw "$OutDirectory exists: give a new folder" }
# Before the work: what a finished package could not repair.
Test-Source; Test-Build $Artifact; Test-Shader $Artifact
Stop-OnProblem 'sources and program'
New-Item -ItemType Directory -Force $OutDirectory | Out-Null
$OutDirectory = (Resolve-Path -LiteralPath $OutDirectory).Path
$stage = Join-Path $OutDirectory '_menu'
Add-Type -AssemblyName System.IO.Compression.FileSystem
$archive = [IO.Compression.ZipFile]::OpenRead((Resolve-Path -LiteralPath $MenuZip).Path)
try {
    foreach ($e in $archive.Entries | Where-Object { $_.Name -and $_.FullName -match '^(mods|licenses)/' -and $_.FullName -notmatch '(^|/)\.\.(/|$)' }) {
        $to = Join-Path $stage $e.FullName
        New-Item -ItemType Directory -Force (Split-Path $to -Parent) | Out-Null
        [IO.Compression.ZipFileExtensions]::ExtractToFile($e, $to, $true)
    }
} finally { $archive.Dispose() }
Test-Menu $stage
Stop-OnProblem 'menu'
& (Join-Path $PSScriptRoot 'PACKAGE_AMD.ps1') -Artifact $Artifact -Version $version -RuntimeDlls $RuntimeDlls -Sdl3Dll (Join-Path $RuntimeDlls 'SDL3.dll') -MenuDirectory $stage -OutDirectory $OutDirectory
Remove-Item -LiteralPath $stage -Recurse -Force
$zip = Join-Path $OutDirectory "victory-bogdy-v$version-windows-x64-x86-64-v3.zip"
Test-Everything (Join-Path $OutDirectory 'package') $zip
try { Stop-OnProblem 'package' }
catch { Rename-Item -LiteralPath $zip -NewName "NOT-FOR-RELEASE-$(Split-Path $zip -Leaf)"; throw }
[ordered]@{ version = $version; name = $shown; commit = (Get-Content -LiteralPath (Join-Path $Artifact 'build-info.json') -Raw | ConvertFrom-Json).commit
    zip = (Split-Path $zip -Leaf); zip_sha256 = Get-Sha $zip; zip_size = (Get-Item -LiteralPath $zip).Length
    exe_sha256 = Get-Sha (Join-Path $OutDirectory 'package\victory-amd.exe') } | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $OutDirectory 'package-3.1.1.json') -Encoding utf8
Write-Output "READY=$OutDirectory"
