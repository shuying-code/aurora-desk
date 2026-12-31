[CmdletBinding()] # 类型或参数特性
param(
    # skip WASM rebuild (safe when aurora-server/assets/aurora_core.wasm is already fresh)（中文说明：构建、服务端）
    [switch]$SkipWebCore,
    # build offline using only the local dependency cache（中文说明：构建、缓存）
    [switch]$Offline,
    # build and package only the single unified client bundle (skip server and WASM)（中文说明：构建、客户端）
    [switch]$ClientOnly,
    [string]$TargetDir = $env:CARGO_TARGET_DIR # 类型或参数特性
) # 结束代码块

$ErrorActionPreference = "Stop" # 设置严格/错误处理模式
$repoRoot = Split-Path -Parent $PSScriptRoot # 变量赋值 $repoRoot
if (-not $TargetDir) { # 条件判断
    $TargetDir = Join-Path $repoRoot "target" # 变量赋值 $TargetDir
} # 结束代码块
if (-not (Test-Path $TargetDir)) { # 条件判断
    New-Item -ItemType Directory -Force -Path $TargetDir | Out-Null # 创建文件或目录
} # 结束代码块
$env:CARGO_TARGET_DIR = $TargetDir # 变量赋值 $env:CARGO_TARGET_DIR

Push-Location $repoRoot # 执行脚本语句
try { # 异常捕获块
    $offlineArgs = @() # 变量赋值 $offlineArgs
    if ($Offline) { $offlineArgs = @('--offline') } # 条件判断
    if ($ClientOnly) { # 条件判断
        Write-Host "==> cargo build --release (aurora-client only)" # 输出提示信息
        cargo build --release -p aurora-client --bin aurora-client @offlineArgs # 执行脚本语句
        if ($LASTEXITCODE -ne 0) { # 条件判断
            throw "cargo build failed with exit code $LASTEXITCODE" # 抛出异常
        } # 结束代码块
    } # 结束代码块
    else { # 否则分支
        Write-Host "==> cargo build --release (aurora-client, aurora-server)" # 输出提示信息
        cargo build --release -p aurora-client --bin aurora-client -p aurora-server --bin aurora-server @offlineArgs # 执行脚本语句
        if ($LASTEXITCODE -ne 0) { # 条件判断
            throw "cargo build failed with exit code $LASTEXITCODE" # 抛出异常
        } # 结束代码块

        if (-not $SkipWebCore) { # 条件判断
            Write-Host "==> build-web-core.ps1" # 输出提示信息
            & (Join-Path $PSScriptRoot "build-web-core.ps1") -TargetDir $TargetDir -Offline:$Offline # 执行脚本语句
            Write-Host "==> rebuild aurora-server to embed the new WASM" # 输出提示信息
            cargo build -p aurora-server --release @offlineArgs # 执行脚本语句
            if ($LASTEXITCODE -ne 0) { # 条件判断
                throw "cargo build (server) failed with exit code $LASTEXITCODE" # 抛出异常
            } # 结束代码块
        } # 结束代码块
    } # 结束代码块

    # server: single unified binary (embeds web console, browser client, P2P rendezvous and probe subcommand)（中文说明：客户端、服务端）
    $serverPackage = @{ # 变量赋值 $serverPackage
        Dir = Join-Path $repoRoot "dist\aurora-server-windows-x64" # 执行脚本语句
        Zip = Join-Path $repoRoot "dist\aurora-server-windows-x64.zip" # 执行脚本语句
        Bins = @("aurora-server.exe") # 执行脚本语句
    } # 结束代码块
    # client: single unified binary (GUI, host, probe, and Windows secure desktop service)（中文说明：服务、客户端）
    $clientPackage = @{ # 变量赋值 $clientPackage
        Dir = Join-Path $repoRoot "dist\aurora-client-windows-x64" # 执行脚本语句
        Zip = Join-Path $repoRoot "dist\aurora-client-windows-x64.zip" # 执行脚本语句
        Bins = @("aurora-client.exe") # 执行脚本语句
    } # 结束代码块

    $packagesToBuild = if ($ClientOnly) { @($clientPackage) } else { @($serverPackage, $clientPackage) } # 变量赋值 $packagesToBuild
    $release = Join-Path $TargetDir "release" # 变量赋值 $release
    foreach ($package in $packagesToBuild) { # 遍历循环
        if (Test-Path $package.Dir) { # 条件判断
            Remove-Item -LiteralPath $package.Dir -Recurse -Force # 删除文件或目录
        } # 结束代码块
        New-Item -ItemType Directory -Force -Path $package.Dir | Out-Null # 创建文件或目录
        foreach ($name in $package.Bins) { # 遍历循环
            $source = Join-Path $release $name # 变量赋值 $source
            if (-not (Test-Path $source)) { # 条件判断
                throw "missing release binary: $source" # 抛出异常
            } # 结束代码块
            Copy-Item -LiteralPath $source -Destination $package.Dir # 复制文件或目录
        } # 结束代码块
        Copy-Item (Join-Path $repoRoot "README.md") $package.Dir # 复制文件或目录
        Copy-Item -Recurse (Join-Path $repoRoot "docs") (Join-Path $package.Dir "docs") # 复制文件或目录
        if ($package.Bins -contains "aurora-server.exe" -and (Test-Path (Join-Path $repoRoot "start-server.bat"))) { # 条件判断
            Copy-Item (Join-Path $repoRoot "start-server.bat") $package.Dir # 复制文件或目录
        } # 结束代码块

        if (Test-Path $package.Zip) { # 条件判断
            Remove-Item -LiteralPath $package.Zip -Force # 删除文件或目录
        } # 结束代码块
        Compress-Archive -Path (Join-Path $package.Dir "*") -DestinationPath $package.Zip -Force # 执行脚本语句
        Write-Host "packaged: $($package.Zip)" # 输出提示信息
    } # 结束代码块
} # 结束代码块
finally { # 最终清理逻辑
    Pop-Location # 执行脚本语句
} # 结束代码块
