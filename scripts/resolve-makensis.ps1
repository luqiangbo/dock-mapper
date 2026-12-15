#Requires -Version 7.0
[CmdletBinding()]
param([switch]$AllowMissing)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$command = Get-Command makensis.exe -CommandType Application -ErrorAction SilentlyContinue
if ($command) {
    return $command.Source
}

foreach ($programFiles in @(${env:ProgramFiles(x86)}, $env:ProgramFiles)) {
    if ($programFiles) {
        $candidate = Join-Path $programFiles 'NSIS/makensis.exe'
        if (Test-Path -LiteralPath $candidate -PathType Leaf) {
            return $candidate
        }
    }
}

if (-not $AllowMissing) {
    throw 'makensis.exe not found in PATH or the NSIS installation directories. Install NSIS before packaging with -Nsis.'
}
