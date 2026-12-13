# Integration check: even an inherited FCAM_ABLAGE must never receive test artifacts.
# Uses an isolated empty directory, never the user's configured destination.
param([Alias('Fenster')][switch]$Window)
$ErrorActionPreference = 'Stop'
$repo = Split-Path $PSScriptRoot -Parent
$sentinel = Join-Path $repo ('target\package-copy-check-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $sentinel | Out-Null
$previousDestination = $env:FCAM_ABLAGE
try {
    $env:FCAM_ABLAGE = $sentinel
    & (Join-Path $PSScriptRoot 'package.ps1') -Test -Window:$Window
    if ($LASTEXITCODE -ne 0) { throw "Package verification failed: $LASTEXITCODE" }
    if (@(Get-ChildItem -LiteralPath $sentinel -Force).Count -ne 0) {
        throw 'Test packaging copied files to FCAM_ABLAGE.'
    }
    if ($env:FCAM_ABLAGE -ne $sentinel) {
        throw 'Test packaging changed the caller environment.'
    }
    'PASS: -Test left the isolated FCAM_ABLAGE directory empty and its environment unchanged.'
} finally {
    $env:FCAM_ABLAGE = $previousDestination
    # Remove only this empty sentinel. A failed check leaves unexpected files for inspection.
    if (@(Get-ChildItem -LiteralPath $sentinel -Force).Count -eq 0) {
        Remove-Item -LiteralPath $sentinel
    }
}
