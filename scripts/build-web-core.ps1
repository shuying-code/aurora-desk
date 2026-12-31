[CmdletBinding()] # 类型或参数特性
param(
    # 仅使用本地依赖缓存，不访问网络（适合无网络或已缓存机器）
    [switch]$Offline,
    [string]$TargetDir = $env:CARGO_TARGET_DIR # 类型或参数特性
) # 结束代码块

$ErrorActionPreference = "Stop" # 设置严格/错误处理模式
$repoRoot = Split-Path -Parent $PSScriptRoot # 变量赋值 $repoRoot
if (-not $TargetDir) { # 条件判断
    $TargetDir = Join-Path $repoRoot "target" # 变量赋值 $TargetDir
} # 结束代码块
$env:CARGO_TARGET_DIR = $TargetDir # 变量赋值 $env:CARGO_TARGET_DIR

Push-Location $repoRoot # 执行脚本语句
try { # 异常捕获块
    $offlineArgs = @() # 变量赋值 $offlineArgs
    if ($Offline) { $offlineArgs = @('--offline') } # 条件判断
    cargo build -p aurora-web-core --target wasm32-unknown-unknown --release @offlineArgs # 执行脚本语句
    if ($LASTEXITCODE -ne 0) { # 条件判断
        throw "cargo build failed with exit code $LASTEXITCODE" # 抛出异常
    } # 结束代码块

    $source = Join-Path $TargetDir "wasm32-unknown-unknown\release\aurora_web_core.wasm" # 变量赋值 $source
    $destination = Join-Path $repoRoot "aurora-server\assets\aurora_core.wasm" # 变量赋值 $destination
    Copy-Item -LiteralPath $source -Destination $destination -Force # 复制文件或目录
    $bytes = (Get-Item -LiteralPath $destination).Length # 变量赋值 $bytes
    Write-Host "aurora_core.wasm copied to $destination ($bytes bytes)" # 输出提示信息
} # 结束代码块
finally { # 最终清理逻辑
    Pop-Location # 执行脚本语句
} # 结束代码块
