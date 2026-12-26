[CmdletBinding()]
param(
    # 跳过 WASM 重建（aurora_core.wasm 已是最新时可用）
    [switch]$SkipWebCore,
    # 仅使用本地依赖缓存，不访问网络（适合无网络或已缓存机器）
    [switch]$Offline,
    [string]$TargetDir = $env:CARGO_TARGET_DIR
)

$ErrorActionPreference = "Stop"
& (Join-Path $PSScriptRoot "build-all-split.ps1") -SkipWebCore:$SkipWebCore -Offline:$Offline -TargetDir $TargetDir
