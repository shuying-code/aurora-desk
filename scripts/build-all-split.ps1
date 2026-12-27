[CmdletBinding()]
param(
    # skip WASM rebuild (safe when aurora-server/assets/aurora_core.wasm is already fresh)
    [switch]$SkipWebCore,
    # build offline using only the local dependency cache
    [switch]$Offline,
    # build and package only the single unified client bundle (skip server and WASM)
    [switch]$ClientOnly,
    [string]$TargetDir = $env:CARGO_TARGET_DIR
)

$ErrorActionPreference = "Stop"
$repoRoot = Split-Path -Parent $PSScriptRoot
if (-not $TargetDir) {
    $TargetDir = Join-Path $repoRoot "target"
}
if (-not (Test-Path $TargetDir)) {
    New-Item -ItemType Directory -Force -Path $TargetDir | Out-Null
}
$env:CARGO_TARGET_DIR = $TargetDir

Push-Location $repoRoot
try {
    $offlineArgs = @()
    if ($Offline) { $offlineArgs = @('--offline') }
    if ($ClientOnly) {
        Write-Host "==> cargo build --release (aurora-client only)"
        cargo build --release -p aurora-client --bin aurora-client @offlineArgs
        if ($LASTEXITCODE -ne 0) {
            throw "cargo build failed with exit code $LASTEXITCODE"
        }
    }
    else {
        Write-Host "==> cargo build --release (aurora-client, aurora-server)"
        cargo build --release -p aurora-client --bin aurora-client -p aurora-server --bin aurora-server @offlineArgs
        if ($LASTEXITCODE -ne 0) {
            throw "cargo build failed with exit code $LASTEXITCODE"
        }

        if (-not $SkipWebCore) {
            Write-Host "==> build-web-core.ps1"
            & (Join-Path $PSScriptRoot "build-web-core.ps1") -TargetDir $TargetDir -Offline:$Offline
            Write-Host "==> rebuild aurora-server to embed the new WASM"
            cargo build -p aurora-server --release @offlineArgs
            if ($LASTEXITCODE -ne 0) {
                throw "cargo build (server) failed with exit code $LASTEXITCODE"
            }
        }
    }

    # server: single unified binary (embeds web console, browser client, P2P rendezvous and probe subcommand)
    $serverPackage = @{
        Dir = Join-Path $repoRoot "dist\aurora-server-windows-x64"
        Zip = Join-Path $repoRoot "dist\aurora-server-windows-x64.zip"
        Bins = @("aurora-server.exe")
    }
    # client: single unified binary (GUI, host, probe, and Windows secure desktop service)
    $clientPackage = @{
        Dir = Join-Path $repoRoot "dist\aurora-client-windows-x64"
        Zip = Join-Path $repoRoot "dist\aurora-client-windows-x64.zip"
        Bins = @("aurora-client.exe")
    }

    $packagesToBuild = if ($ClientOnly) { @($clientPackage) } else { @($serverPackage, $clientPackage) }
    $release = Join-Path $TargetDir "release"
    foreach ($package in $packagesToBuild) {
        if (Test-Path $package.Dir) {
            Remove-Item -LiteralPath $package.Dir -Recurse -Force
        }
        New-Item -ItemType Directory -Force -Path $package.Dir | Out-Null
        foreach ($name in $package.Bins) {
            $source = Join-Path $release $name
            if (-not (Test-Path $source)) {
                throw "missing release binary: $source"
            }
            Copy-Item -LiteralPath $source -Destination $package.Dir
        }
        Copy-Item (Join-Path $repoRoot "README.md") $package.Dir
        Copy-Item -Recurse (Join-Path $repoRoot "docs") (Join-Path $package.Dir "docs")
        if ($package.Bins -contains "aurora-server.exe" -and (Test-Path (Join-Path $repoRoot "start-server.bat"))) {
            Copy-Item (Join-Path $repoRoot "start-server.bat") $package.Dir
        }

        if (Test-Path $package.Zip) {
            Remove-Item -LiteralPath $package.Zip -Force
        }
        Compress-Archive -Path (Join-Path $package.Dir "*") -DestinationPath $package.Zip -Force
        Write-Host "packaged: $($package.Zip)"
    }
}
finally {
    Pop-Location
}
