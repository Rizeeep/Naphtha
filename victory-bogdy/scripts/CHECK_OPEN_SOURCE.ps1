# VIctory Bogdy V3.0: is this repository ready to be published as open source? Scans the files Git tracks (nothing is
# changed, nothing is sent anywhere) and exits 1 listing what is not:
#   1. personal paths (C:\Users\..., /home/<name>/, the maker's game folder) and personal emails in our own files;
#   2. secrets (private keys, tokens, credentials);
#   3. binaries and files over the size limit that should not be in Git;
#   4. references to GitHub in our own files (the project points to git.victorybogdy.com);
#   5. the required files (LICENSE, README.md, CONTRIBUTING.md, NOTICE.md, THIRD_PARTY_NOTICES.txt).
# Vendored third-party code (third-party\, crates\bogdy-gpu\d3d12ma\) keeps its own authors, emails and links.
# -History also lists the author and committer emails of the commits (a warning, not a failure: rewriting history is
# the maker's decision at publish time; see docs\OPEN_SOURCE_PUBLISH.md).
[CmdletBinding()]
param([switch]$History, [int]$MaxMB = 5)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$root = Split-Path -Parent $PSScriptRoot
$problems = [System.Collections.Generic.List[string]]::new()
$allowedAuthor = 'development@victory-bogdy.invalid'

$files = @(& git -C $root ls-files) | Where-Object { $_ }
if (!$files) { throw 'git ls-files returned nothing' }
$vendored = '^(third-party/|crates/bogdy-gpu/d3d12ma/)'
$own = @($files | Where-Object { $_ -notmatch $vendored -and $_ -ne 'Cargo.lock' -and $_ -ne 'scripts/CHECK_OPEN_SOURCE.ps1' -and $_ -ne 'THIRD_PARTY_NOTICES.txt' -and $_ -notmatch '^packaging/licenses/' })
$textExt = '\.(rs|toml|md|txt|ps1|psm1|sh|cmd|json|ini|yml|yaml|hlsl|hlsli|h|cpp|c|rc|manifest|lock|sha256|gitignore|gitattributes)$'
$ownText = @($own | Where-Object { $_ -match $textExt -or $_ -notmatch '\.[A-Za-z0-9]+$' })

# Allowed email shapes in our own files.
$okEmail = '(@victory-bogdy\.invalid$|@example\.(com|org)$|noreply|@localhost$|@source\.word$)'
# What counts as personal.
$pathRx = [regex]'(?i)(C:\\Users\\[^\\\s"''`]+|C:/Users/[^/\s"''`]+|/home/[a-z][a-z0-9_-]*/|/Users/[A-Za-z][A-Za-z0-9_-]*/)'
$okPath = '(?i)(C:\\Users\\(Public|Default|<|%|\$|\{|user\b|username|you\b|name\b)|/home/(user|username|you|name|deck|player)/|/Users/(user|username|you)/|C:\\Users\\\.\.)'
$gamePathRx = [regex]'(?i)C:\\GTA 6|C:/GTA 6'
$emailRx = [regex]'[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}'
$secretRx = [regex]'(-----BEGIN [A-Z ]*PRIVATE KEY-----|ghp_[A-Za-z0-9]{30,}|gho_[A-Za-z0-9]{30,}|AKIA[0-9A-Z]{16}|xox[baprs]-[A-Za-z0-9-]{10,}|(?i:(api[_-]?key|secret|passwd|password|access[_-]?token|auth[_-]?token)\s*[:=]\s*["''][A-Za-z0-9/+_\-]{16,}["'']))'
$githubRx = [regex]'(?i)github\.com|githubusercontent\.com|ghcr\.io'

foreach ($f in $ownText) {
    $full = Join-Path $root $f
    if (!(Test-Path -LiteralPath $full)) { continue }
    # Quick look at the whole file first: the big generated shaders have thousands of lines and nothing to report.
    $whole = [IO.File]::ReadAllText($full)
    if (!$pathRx.IsMatch($whole) -and !$gamePathRx.IsMatch($whole) -and !$emailRx.IsMatch($whole) -and !$secretRx.IsMatch($whole) -and !$githubRx.IsMatch($whole)) { continue }
    $n = 0
    foreach ($line in ($whole -split "`n")) {
        $n++
        foreach ($m in $pathRx.Matches($line)) { if ($m.Value -notmatch $okPath) { $problems.Add("personal path  ${f}:$n  $($m.Value)") } }
        if ($gamePathRx.IsMatch($line) -and $f -notmatch '^(CHANGELOG\.md|docs/)') { $problems.Add("maker's game folder  ${f}:$n") }
        foreach ($m in $emailRx.Matches($line)) { if ($m.Value -notmatch $okEmail) { $problems.Add("email  ${f}:$n  $($m.Value)") } }
        if ($secretRx.IsMatch($line)) { $problems.Add("possible secret  ${f}:$n") }
        # CHECK_*_CONTRACT scripts and this one name GitHub only to forbid it.
        if ($githubRx.IsMatch($line) -and $f -notmatch '^(scripts/CHECK_.*\.ps1|NOTICE\.md)$') { $problems.Add("GitHub reference  ${f}:$n") }
    }
}

foreach ($f in $files) {
    $full = Join-Path $root $f
    if (!(Test-Path -LiteralPath $full)) { continue }
    $len = (Get-Item -LiteralPath $full).Length
    if ($f -match '\.(exe|dll|pdb|zip|7z|rar|msi|so|dmp|mdmp|rpf|xvd|pem|key|pfx)$') { $problems.Add("binary or secret-type file tracked  $f") }
    elseif ($len -gt $MaxMB * 1MB -and $f -notmatch '^shaders/') { $problems.Add("file over $MaxMB MB  $f ($([math]::Round($len / 1MB, 1)) MB)") }
}
foreach ($f in 'LICENSE', 'README.md', 'CONTRIBUTING.md', 'NOTICE.md', 'THIRD_PARTY_NOTICES.txt') {
    if ($f -notin $files) { $problems.Add("missing file  $f") }
}

$warnings = [System.Collections.Generic.List[string]]::new()
if ($History) {
    $log = @(& git -C $root log --format='%an <%ae>|%cn <%ce>') | ForEach-Object { $_ -split '\|' } | Sort-Object -Unique
    foreach ($id in $log) {
        $mail = if ($id -match '<([^>]+)>') { $Matches[1] } else { $id }
        if ($mail -ne $allowedAuthor -and $mail -notmatch 'noreply|users\.noreply') { $warnings.Add("history: $id") }
    }
}

foreach ($w in $warnings) { Write-Output "WARN   $w" }
if ($problems.Count) {
    $problems | Select-Object -First 200 | ForEach-Object { Write-Output "FAIL   $_" }
    if ($problems.Count -gt 200) { Write-Output "FAIL   ... and $($problems.Count - 200) more" }
    exit 1
}
Write-Output "open source: $($ownText.Count) own text files and $($files.Count) tracked files scanned: no personal paths or emails, no secrets, no binaries$(if ($warnings.Count) { "; $($warnings.Count) history warnings" })"
