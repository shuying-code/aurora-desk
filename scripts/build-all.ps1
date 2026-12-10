[CmdletBinding()]
param(
    # 跳过 WASM 重建（aurora_core.wasm 已是最新时可用）
    [switch]$SkipWebCore,
    # 仅使用本地依赖缓存，不访问网络（适合无网络或已缓存机器）
    [switch]$Offline,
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
    Write-Host "==> cargo build --workspace --release"
    cargo build --workspace --release @offlineArgs
    if ($LASTEXITCODE -ne 0) {
        throw "cargo build failed with exit code $LASTEXITCODE"
    }

    if (-not $SkipWebCore) {
        Write-Host "==> build-web-core.ps1"
        & (Join-Path $PSScriptRoot "build-web-core.ps1") -TargetDir $TargetDir -Offline:$Offline
        Write-Host "==> rebuild aurora-relay to embed the new WASM"
        cargo build -p aurora-relay --release @offlineArgs
        if ($LASTEXITCODE -ne 0) {
            throw "cargo build (relay) failed with exit code $LASTEXITCODE"
        }
    }

    $pkg = Join-Path $repoRoot "dist\aurora-desk-windows-x64"
    if (Test-Path $pkg) {
        Remove-Item -LiteralPath $pkg -Recurse -Force
    }
    New-Item -ItemType Directory -Force -Path $pkg | Out-Null
    $release = Join-Path $TargetDir "release"
    foreach ($name in @("aurora-client.exe", "aurora-host.exe", "aurora-relay.exe", "aurora-p2p-server.exe", "aurora-p2p-probe.exe")) {
    foreach ($name in @("aurora-client.exe", "aurora-host.exe", "aurora-relay.exe", "aurora-p2p-probe.exe")) {
        $source = Join-Path $release $name
        if (-not (Test-Path $source)) {
            throw "missing release binary: $source"
        }
        Copy-Item -LiteralPath $source -Destination $pkg
    }
    Copy-Item (Join-Path $repoRoot "README.md") $pkg
    Copy-Item -Recurse (Join-Path $repoRoot "docs") (Join-Path $pkg "docs")

    $zip = Join-Path $repoRoot "dist\aurora-desk-windows-x64.zip"
    if (Test-Path $zip) {
        Remove-Item -LiteralPath $zip -Force
    }
    Compress-Archive -Path (Join-Path $pkg "*") -DestinationPath $zip -Force
    Write-Host "packaged: $zip"
}
finally {
    Pop-Location
}
