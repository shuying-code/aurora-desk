[CmdletBinding()]
param(
    # 跳过 WASM 重建（aurora_core.wasm 已是最新时可用）
    [switch]$SkipWebCore,
    # 仅使用本地依赖缓存，不访问网络（适合无网络或已缓存机器）
    [switch]$Offline,
    # 仅构建并打包单个整合客户端包，不构建服务端与 WASM
    [switch]$ClientOnly,
    [string]$TargetDir = $env:CARGO_TARGET_DIR
)

$ErrorActionPreference = "Stop"
& (Join-Path $PSScriptRoot "build-all-split.ps1") -SkipWebCore:$SkipWebCore -Offline:$Offline -ClientOnly:$ClientOnly -TargetDir $TargetDir
