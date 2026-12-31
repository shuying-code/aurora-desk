[CmdletBinding()] # 类型或参数特性
param(
    # 要构建的 ABI：arm64 / armv7 / all（默认 all）
    [ValidateSet('arm64', 'armv7', 'all')] # 类型或参数特性
    [string]$Abi = 'all',
    # cargo 构建缓存目录（不要放在 F: 盘源码目录，避免写满系统盘）
    [string]$TargetDir = $env:CARGO_TARGET_DIR,
    # 不重新生成签名的开发 keystore（默认缺失时自动生成）
    [switch]$KeepKeystore # 类型或参数特性
) # 结束代码块

$ErrorActionPreference = 'Stop' # 设置严格/错误处理模式
$repoRoot = Split-Path -Parent $PSScriptRoot # 变量赋值 $repoRoot
$clientDir = Join-Path $repoRoot 'crates\aurora-android' # 变量赋值 $clientDir
$distDir = Join-Path $repoRoot 'dist\android' # 变量赋值 $distDir

# ---- Android SDK / NDK 探测（常见安装位置，可按需改写） ----
$androidHome = if ($env:ANDROID_HOME) { $env:ANDROID_HOME } else { 'C:\Android\sdk' } # 变量赋值 $androidHome
if (-not (Test-Path $androidHome)) { # 条件判断
    throw "找不到 Android SDK（$androidHome）。请安装 SDK 后重试，或设置 ANDROID_HOME。" # 抛出异常
} # 结束代码块
$ndkHome = $env:ANDROID_NDK_HOME # 变量赋值 $ndkHome
if (-not $ndkHome) { # 条件判断
    $ndkCandidates = Get-ChildItem (Join-Path $androidHome 'ndk') -Directory -ErrorAction SilentlyContinue |
        Sort-Object Name -Descending | Select-Object -ExpandProperty FullName # 执行脚本语句
    $ndkHome = $ndkCandidates | Select-Object -First 1 # 变量赋值 $ndkHome
} # 结束代码块
if (-not $ndkHome -or -not (Test-Path $ndkHome)) { # 条件判断
    throw "找不到 Android NDK。请设置 ANDROID_NDK_HOME。" # 抛出异常
} # 结束代码块
Write-Host "使用 SDK: $androidHome" # 输出提示信息
Write-Host "使用 NDK: $ndkHome" # 输出提示信息

$javaHome = if ($env:JAVA_HOME) { $env:JAVA_HOME } else { 'D:\app\jdk-17.0.20.8-hotspot' } # 变量赋值 $javaHome
if (-not (Test-Path $javaHome)) { # 条件判断
    throw "找不到 JDK 17（$javaHome）。请设置 JAVA_HOME。" # 抛出异常
} # 结束代码块

# build-tools 与 platform-tools 取已安装的最高版本
$buildTools = Get-ChildItem (Join-Path $androidHome 'build-tools') -Directory -ErrorAction SilentlyContinue |
    Sort-Object { [version]$_.Name } -Descending | Select-Object -First 1 -ExpandProperty FullName # 执行脚本语句
if (-not $buildTools) { throw 'Android SDK 缺少 build-tools。' } # 条件判断

# NDK r26 的 API 级 clang 包装：23 与 metadata 里的 min_sdk_version 对齐
$ndkBin = Join-Path $ndkHome 'toolchains\llvm\prebuilt\windows-x86_64\bin' # 变量赋值 $ndkBin
if (-not (Test-Path $ndkBin)) { throw "NDK 布局与预期不符：$ndkBin" } # 条件判断
$aarch64Cc = Join-Path $ndkBin 'aarch64-linux-android23-clang.cmd' # 变量赋值 $aarch64Cc
$aarch64Cxx = Join-Path $ndkBin 'aarch64-linux-android23-clang++.cmd' # 变量赋值 $aarch64Cxx
$armv7Cc = Join-Path $ndkBin 'armv7a-linux-androideabi23-clang.cmd' # 变量赋值 $armv7Cc
$armv7Cxx = Join-Path $ndkBin 'armv7a-linux-androideabi23-clang++.cmd' # 变量赋值 $armv7Cxx
$llvmAr = Join-Path $ndkBin 'llvm-ar.exe' # 变量赋值 $llvmAr

$abis = @() # 变量赋值 $abis
if ($Abi -eq 'all' -or $Abi -eq 'arm64') { $abis += 'arm64' } # 条件判断
if ($Abi -eq 'all' -or $Abi -eq 'armv7') { $abis += 'armv7' } # 条件判断

# 环境一次设置，对每个 ABI 复用（可按需覆盖对应 triple 的工具变量）
$env:PATH = "$ndkBin;$buildTools;$(Join-Path $androidHome 'platform-tools');$env:PATH" # 变量赋值 $env:PATH
$env:ANDROID_HOME = $androidHome # 变量赋值 $env:ANDROID_HOME
$env:ANDROID_SDK_ROOT = $androidHome # 变量赋值 $env:ANDROID_SDK_ROOT
$env:ANDROID_NDK_HOME = $ndkHome # 变量赋值 $env:ANDROID_NDK_HOME
$env:ANDROID_NDK_ROOT = $ndkHome # 变量赋值 $env:ANDROID_NDK_ROOT
$env:JAVA_HOME = $javaHome # 变量赋值 $env:JAVA_HOME

if (-not $TargetDir) { # 条件判断
    $TargetDir = Join-Path $env:TEMP 'aurora-android-build' # 变量赋值 $TargetDir
} # 结束代码块
$env:CARGO_TARGET_DIR = $TargetDir # 变量赋值 $env:CARGO_TARGET_DIR
New-Item -ItemType Directory -Force -Path $TargetDir | Out-Null # 创建文件或目录
New-Item -ItemType Directory -Force -Path $distDir | Out-Null # 创建文件或目录

# ---- 开发签名 keystore：仅用于本机构建与 CI 产物，正式发布需替换 ----
$keystore = Join-Path $clientDir 'android\aurora-desk.jks' # 变量赋值 $keystore
$keyPassword = 'aurora-desk-dev' # 变量赋值 $keyPassword
if (-not (Test-Path $keystore) -and -not $KeepKeystore) { # 条件判断
    Write-Host "生成开发签名 keystore：$keystore" # 输出提示信息
    & (Join-Path $javaHome 'bin\keytool.exe') -genkeypair `
        -keystore $keystore -alias aurora-desk -keyalg RSA -keysize 2048 `
        -validity 10000 -storepass $keyPassword -keypass $keyPassword `
        -dname 'CN=Aurora Desk Dev, O=Aurora Desk, C=CN' | Out-Null # 执行脚本语句
    if ($LASTEXITCODE -ne 0) { throw 'keytool 生成 keystore 失败' } # 条件判断
} elseif (-not (Test-Path $keystore)) { # 否则若满足条件
    throw "找不到 keystore：$keystore（不要在生产缺 file 的机器使用 -KeepKeystore）" # 抛出异常
} # 结束代码块

Push-Location $repoRoot # 执行脚本语句
try { # 异常捕获块
    foreach ($abi in $abis) { # 遍历循环
        $target = 'arm64'; $cc = $aarch64Cc; $cxx = $aarch64Cxx # 变量赋值 $target
        if ($abi -eq 'armv7') { # 条件判断
            $target = 'armv7-linux-androideabi' # 变量赋值 $target
            $cc = $armv7Cc; $cxx = $armv7Cxx # 变量赋值 $cc
        } else { # 否则分支
            $target = 'aarch64-linux-android' # 变量赋值 $target
        } # 结束代码块
        $envTriple = $target.Replace('-', '_') # 变量赋值 $envTriple
        Set-Item -Path ("env:CC_$envTriple") -Value $cc # 执行脚本语句
        Set-Item -Path ("env:CXX_$envTriple") -Value $cxx # 执行脚本语句
        Set-Item -Path ("env:AR_$envTriple") -Value $llvmAr # 执行脚本语句
        Set-Item -Path ("env:CARGO_TARGET_$($envTriple.ToUpper())_LINKER") -Value $cc # 执行脚本语句

        Write-Host "构建 APK（$target）..." # 输出提示信息
        cargo apk build --release --lib --target $target -p aurora-android # 执行脚本语句
        if ($LASTEXITCODE -ne 0) { throw "cargo apk 构建失败（$target）" } # 条件判断

        # cargo-apk 对同一 apk_name 只写一个固定文件名，按 ABI 立即另存
        $builtApk = Join-Path $TargetDir "release\apk\aurora-desk-viewer.apk" # 变量赋值 $builtApk
        $suffix = if ($abi -eq 'arm64') { 'arm64' } else { 'armeabi-v7a' } # 变量赋值 $suffix
        $outApk = Join-Path $distDir "aurora-desk-viewer-$suffix.apk" # 变量赋值 $outApk
        Copy-Item -LiteralPath $builtApk -Destination $outApk -Force # 复制文件或目录

        & (Join-Path $buildTools 'apksigner.bat') verify $outApk | Out-Null # 执行脚本语句
        if ($LASTEXITCODE -ne 0) { throw "APK 签名校验失败（$outApk）" } # 条件判断
        $size = [math]::Round((Get-Item -LiteralPath $outApk).Length / 1MB, 2) # 变量赋值 $size
        Write-Host "→ $outApk（$size MB，签名 OK）" # 输出提示信息
    } # 结束代码块
} # 结束代码块
finally { # 最终清理逻辑
    Pop-Location # 执行脚本语句
} # 结束代码块
