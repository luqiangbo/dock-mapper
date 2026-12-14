#Requires -Version 7.0
[CmdletBinding()]
param(
    [string]$OutputDir = 'dist',
    [string]$Version = '',
    [switch]$KillRunning,
    [switch]$RunTests,
    [switch]$Zip,
    [switch]$Nsis
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
Push-Location $repoRoot
try {
    if ($KillRunning) {
        $running = Get-Process -Name 'dock-mapper' -ErrorAction SilentlyContinue
        if ($running) {
            Write-Host "Stopping running dock-mapper process(es)..."
            $running | Stop-Process -Force
            Start-Sleep -Milliseconds 300
        }
    }

    # Pre-create build subdirs required by Cargo 1.100.1 + ort-sys 2.0.0-rc.12
    New-Item -ItemType Directory -Force -Path (Join-Path $repoRoot 'target/release/build/examples') | Out-Null
    New-Item -ItemType Directory -Force -Path (Join-Path $repoRoot 'target/release/build/deps') | Out-Null

    if ($RunTests) {
        New-Item -ItemType Directory -Force -Path (Join-Path $repoRoot 'target/debug/build/examples') | Out-Null
        New-Item -ItemType Directory -Force -Path (Join-Path $repoRoot 'target/debug/build/deps') | Out-Null
        Write-Host "Running workspace tests (--locked)..."
        & cargo test --workspace --locked
        if ($LASTEXITCODE -ne 0) {
            throw "cargo test --workspace --locked failed with exit code $LASTEXITCODE"
        }
    }

    Write-Host "Building dock-mapper release binary (--locked)..."
    & cargo build -p dock-mapper --release --locked
    if ($LASTEXITCODE -ne 0) {
        throw "cargo build -p dock-mapper --release --locked failed with exit code $LASTEXITCODE"
    }

    $exeSrc = Join-Path $repoRoot 'target/release/dock-mapper.exe'
    $ocrSrcDir = Join-Path $repoRoot 'resources/ocr'
    if (-not (Test-Path $exeSrc)) {
        throw "Release executable not found: $exeSrc"
    }
    if (-not (Test-Path $ocrSrcDir)) {
        throw "OCR resources directory not found: $ocrSrcDir"
    }

    $distPath = if ([System.IO.Path]::IsPathRooted($OutputDir)) {
        $OutputDir
    } else {
        Join-Path $repoRoot $OutputDir
    }

    if (Test-Path $distPath) {
        Remove-Item -Recurse -Force -Path $distPath
    }
    $distOcrDir = Join-Path $distPath 'resources/ocr'
    New-Item -ItemType Directory -Force -Path $distOcrDir | Out-Null

    $exeDst = Join-Path $distPath 'dock-mapper.exe'
    Copy-Item -Force -Path $exeSrc -Destination $exeDst
    Copy-Item -Force -Path (Join-Path $ocrSrcDir '*') -Destination $distOcrDir

    $exeInfo = Get-Item $exeDst
    $distFiles = Get-ChildItem -Recurse -File -Path $distPath
    $distTotalBytes = ($distFiles | Measure-Object -Property Length -Sum).Sum

    Write-Host ""
    Write-Host ("Packaged output: {0}" -f $distPath)
    Write-Host ("  dock-mapper.exe : {0:N2} MiB ({1:N0} bytes)" -f ($exeInfo.Length / 1MB), $exeInfo.Length)
    Write-Host ("  dist total      : {0:N2} MiB ({1:N0} bytes, {2} files)" -f ($distTotalBytes / 1MB), $distTotalBytes, $distFiles.Count)

    $resolvedVersion = $Version.Trim()
    if (-not $resolvedVersion) {
        $resolvedVersion = '0.1.0'
        $cargoToml = Get-Content -Raw (Join-Path $repoRoot 'Cargo.toml')
        if ($cargoToml -match '(?m)^version\s*=\s*"([^"]+)"') {
            $resolvedVersion = $Matches[1]
        }
    }

    if ($Zip) {
        $zipPath = Join-Path $repoRoot "dock-mapper-win64-$resolvedVersion.zip"
        if (Test-Path $zipPath) {
            Remove-Item -Force -Path $zipPath
        }
        Compress-Archive -Path (Join-Path $distPath '*') -DestinationPath $zipPath -Force
        $zipInfo = Get-Item $zipPath
        Write-Host ("  zip archive     : {0} ({1:N2} MiB, {2:N0} bytes)" -f $zipInfo.Name, ($zipInfo.Length / 1MB), $zipInfo.Length)
    }

    if ($Nsis) {
        $makensisCmd = Get-Command makensis -ErrorAction SilentlyContinue
        if ($makensisCmd) {
            $makensisExe = $makensisCmd.Source
        } else {
            $defaultNsis = 'C:\Program Files (x86)\NSIS\makensis.exe'
            if (Test-Path $defaultNsis) {
                $makensisExe = $defaultNsis
            } else {
                throw "makensis.exe not found in PATH or '$defaultNsis'"
            }
        }
        $nsisScript = Join-Path $repoRoot 'scripts/installer.nsi'
        $iconPath = Join-Path $repoRoot 'resources/icons/icon.ico'
        $installerPath = Join-Path $repoRoot "dock-mapper_${resolvedVersion}_x64-setup.exe"
        if (Test-Path $installerPath) {
            Remove-Item -Force -Path $installerPath
        }
        & $makensisExe `
            "/DPRODUCT_VERSION=$resolvedVersion" `
            "/DDIST_DIR=$distPath" `
            "/DICON_PATH=$iconPath" `
            "/DOUT_FILE=$installerPath" `
            $nsisScript
        if ($LASTEXITCODE -ne 0) {
            throw "makensis failed with exit code $LASTEXITCODE"
        }
        $installerInfo = Get-Item $installerPath
        Write-Host ("  nsis installer  : {0} ({1:N2} MiB, {2:N0} bytes)" -f $installerInfo.Name, ($installerInfo.Length / 1MB), $installerInfo.Length)
    }
}
finally {
    Pop-Location
}
