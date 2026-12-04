[CmdletBinding()]
param(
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
    cargo build -p aurora-web-core --target wasm32-unknown-unknown --release --offline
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
