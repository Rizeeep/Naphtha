#requires -Version 5.1

<#
.SYNOPSIS
Runs the local runtime checks (core libraries and CLI tests) without packaging or launching the game.
.PARAMETER Scope
Kept for compatibility: only Runtime (the default) exists.
.EXAMPLE
.\scripts\check.ps1
#>
[CmdletBinding()]
param(
    [ValidateSet('Runtime', 'Full')]
    [string]$Scope = 'Runtime'
)

$ErrorActionPreference = 'Stop'

function Invoke-Check([string]$Program, [string[]]$Arguments) {
    Write-Host "[$PWD] $Program $($Arguments -join ' ')"
    # Windows PowerShell treats redirected native progress on stderr as errors.
    # Clear the previous status so a process that fails to start cannot pass.
    $ErrorActionPreference = 'Continue'
    $global:LASTEXITCODE = $null
    & $Program @Arguments
    if ($null -eq $global:LASTEXITCODE) { throw "Could not run $Program." }
    if ($global:LASTEXITCODE -ne 0) {
        throw "$Program $($Arguments -join ' ') failed with exit code $global:LASTEXITCODE."
    }
}

$repo = (Get-Item -LiteralPath (Join-Path $PSScriptRoot '..')).FullName
$cargo = (Get-Command cargo -CommandType Application | Select-Object -First 1).Source
Push-Location -LiteralPath $repo
try {
    Invoke-Check $cargo @(
        'test', '--locked', '--lib',
        '-p', 'bogdy-core', '-p', 'bogdy-loader', '-p', 'bogdy-pipeline', '-p', 'bogdy-formats',
        '-p', 'bogdy-deflate', '-p', 'bogdy-opus',
        '-p', 'bogdy-gpu', '-p', 'bogdy-shader', '-p', 'bogdy-hle', '-p', 'bogdy-game', '-p', 'bogdy-ultrawide'
    )
    Invoke-Check $cargo @('test', '--locked', '-p', 'bogdy')
} finally {
    Pop-Location
}
Write-Host 'Runtime checks passed.'
