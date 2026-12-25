# Build a separate settings file for the road test. Never edit the original.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$SourceIni,
    [Parameter(Mandatory)][string]$OutputIni,
    [ValidateSet('default','0.75','1','1.5','2')][string]$Distance='1.5'
)
$ErrorActionPreference='Stop'
$source=(Get-Item -LiteralPath $SourceIni).FullName
$text=[IO.File]::ReadAllText($source)
$values=[ordered]@{tex_lod_scale_global=$Distance; anisotropy='16x'; motion_blur='off'}
foreach($key in $values.Keys) {
    $pattern=[regex]("(?m)^([ `t]*"+[regex]::Escape($key)+"[ `t]*=[ `t]*)[^;#`r`n `t]+")
    if ($pattern.Matches($text).Count -ne 1) {throw "Missing or duplicate setting: $key"}
    $text=$pattern.Replace($text,'${1}'+$values[$key])
}
$dest=$ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutputIni)
$stream=[IO.File]::Open($dest,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write)
try {
    $bytes=[Text.Encoding]::UTF8.GetBytes($text)
    $stream.Write($bytes,0,$bytes.Length)
} finally { $stream.Dispose() }
