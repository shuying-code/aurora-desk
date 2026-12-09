[CmdletBinding()]
param(
    # 仅使用本地依赖缓存，不访问网络（适合无网络或已缓存机器）
    [switch]$Offline,
    [string]$TargetDir = $env:CARGO_TARGET_DIR
)

$ErrorActionPreference = "Stop"
$repoRoot = Split-Path -Parent $PSScriptRoot
if (-not $TargetDir) {
    $TargetDir = Join-Path $repoRoot "target"
}
$env:CARGO_TARGET_DIR = $TargetDir

Push-Location $repoRoot
try {
    $offlineArgs = @()
    if ($Offline) { $offlineArgs = @('--offline') }
    cargo build -p aurora-web-core --target wasm32-unknown-unknown --release @offlineArgs
    if ($LASTEXITCODE -ne 0) {
        throw "cargo build failed with exit code $LASTEXITCODE"
    }

    $source = Join-Path $TargetDir "wasm32-unknown-unknown\release\aurora_web_core.wasm"
    $destination = Join-Path $repoRoot "crates\aurora-relay\assets\aurora_core.wasm"
    Copy-Item -LiteralPath $source -Destination $destination -Force
    $bytes = (Get-Item -LiteralPath $destination).Length
    Write-Host "aurora_core.wasm copied to $destination ($bytes bytes)"
}
finally {
    Pop-Location
}
