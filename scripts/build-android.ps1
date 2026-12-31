[CmdletBinding()]
param(
    # 要构建的 ABI：arm64 / armv7 / all（默认 all）
    [ValidateSet('arm64', 'armv7', 'all')]
    [string]$Abi = 'all',
    # cargo 构建缓存目录（不要放在 F: 盘源码目录，避免写满系统盘）
    [string]$TargetDir = $env:CARGO_TARGET_DIR,
    # 不重新生成签名的开发 keystore（默认缺失时自动生成）
    [switch]$KeepKeystore
)

$ErrorActionPreference = 'Stop'
$repoRoot = Split-Path -Parent $PSScriptRoot
$clientDir = Join-Path $repoRoot 'crates\aurora-android'
$distDir = Join-Path $repoRoot 'dist\android'

# ---- Android SDK / NDK 探测（常见安装位置，可按需改写） ----
$androidHome = if ($env:ANDROID_HOME) { $env:ANDROID_HOME } else { 'C:\Android\sdk' }
if (-not (Test-Path $androidHome)) {
    throw "找不到 Android SDK（$androidHome）。请安装 SDK 后重试，或设置 ANDROID_HOME。"
}
$ndkHome = $env:ANDROID_NDK_HOME
if (-not $ndkHome) {
    $ndkCandidates = Get-ChildItem (Join-Path $androidHome 'ndk') -Directory -ErrorAction SilentlyContinue |
        Sort-Object Name -Descending | Select-Object -ExpandProperty FullName
    $ndkHome = $ndkCandidates | Select-Object -First 1
}
if (-not $ndkHome -or -not (Test-Path $ndkHome)) {
    throw "找不到 Android NDK。请设置 ANDROID_NDK_HOME。"
}
Write-Host "使用 SDK: $androidHome"
Write-Host "使用 NDK: $ndkHome"

$javaHome = if ($env:JAVA_HOME) { $env:JAVA_HOME } else { 'D:\app\jdk-17.0.20.8-hotspot' }
if (-not (Test-Path $javaHome)) {
    throw "找不到 JDK 17（$javaHome）。请设置 JAVA_HOME。"
}

# build-tools 与 platform-tools 取已安装的最高版本
$buildTools = Get-ChildItem (Join-Path $androidHome 'build-tools') -Directory -ErrorAction SilentlyContinue |
    Sort-Object { [version]$_.Name } -Descending | Select-Object -First 1 -ExpandProperty FullName
if (-not $buildTools) { throw 'Android SDK 缺少 build-tools。' }

# NDK r26 的 API 级 clang 包装：23 与 metadata 里的 min_sdk_version 对齐
$ndkBin = Join-Path $ndkHome 'toolchains\llvm\prebuilt\windows-x86_64\bin'
if (-not (Test-Path $ndkBin)) { throw "NDK 布局与预期不符：$ndkBin" }
$aarch64Cc = Join-Path $ndkBin 'aarch64-linux-android23-clang.cmd'
$aarch64Cxx = Join-Path $ndkBin 'aarch64-linux-android23-clang++.cmd'
$armv7Cc = Join-Path $ndkBin 'armv7a-linux-androideabi23-clang.cmd'
$armv7Cxx = Join-Path $ndkBin 'armv7a-linux-androideabi23-clang++.cmd'
$llvmAr = Join-Path $ndkBin 'llvm-ar.exe'

$abis = @()
if ($Abi -eq 'all' -or $Abi -eq 'arm64') { $abis += 'arm64' }
if ($Abi -eq 'all' -or $Abi -eq 'armv7') { $abis += 'armv7' }

# 环境一次设置，对每个 ABI 复用（可按需覆盖对应 triple 的工具变量）
$env:PATH = "$ndkBin;$buildTools;$(Join-Path $androidHome 'platform-tools');$env:PATH"
$env:ANDROID_HOME = $androidHome
$env:ANDROID_SDK_ROOT = $androidHome
$env:ANDROID_NDK_HOME = $ndkHome
$env:ANDROID_NDK_ROOT = $ndkHome
$env:JAVA_HOME = $javaHome

if (-not $TargetDir) {
    $TargetDir = Join-Path $env:TEMP 'aurora-android-build'
}
$env:CARGO_TARGET_DIR = $TargetDir
New-Item -ItemType Directory -Force -Path $TargetDir | Out-Null
New-Item -ItemType Directory -Force -Path $distDir | Out-Null

# ---- 开发签名 keystore：仅用于本机构建与 CI 产物，正式发布需替换 ----
$keystore = Join-Path $clientDir 'android\aurora-desk.jks'
$keyPassword = 'aurora-desk-dev'
if (-not (Test-Path $keystore) -and -not $KeepKeystore) {
    Write-Host "生成开发签名 keystore：$keystore"
    & (Join-Path $javaHome 'bin\keytool.exe') -genkeypair `
        -keystore $keystore -alias aurora-desk -keyalg RSA -keysize 2048 `
        -validity 10000 -storepass $keyPassword -keypass $keyPassword `
        -dname 'CN=Aurora Desk Dev, O=Aurora Desk, C=CN' | Out-Null
    if ($LASTEXITCODE -ne 0) { throw 'keytool 生成 keystore 失败' }
} elseif (-not (Test-Path $keystore)) {
    throw "找不到 keystore：$keystore（不要在生产缺 file 的机器使用 -KeepKeystore）"
}

Push-Location $repoRoot
try {
    foreach ($abi in $abis) {
        $target = 'arm64'; $cc = $aarch64Cc; $cxx = $aarch64Cxx
        if ($abi -eq 'armv7') {
            $target = 'armv7-linux-androideabi'
            $cc = $armv7Cc; $cxx = $armv7Cxx
        } else {
            $target = 'aarch64-linux-android'
        }
        $envTriple = $target.Replace('-', '_')
        Set-Item -Path ("env:CC_$envTriple") -Value $cc
        Set-Item -Path ("env:CXX_$envTriple") -Value $cxx
        Set-Item -Path ("env:AR_$envTriple") -Value $llvmAr
        Set-Item -Path ("env:CARGO_TARGET_$($envTriple.ToUpper())_LINKER") -Value $cc

        Write-Host "构建 APK（$target）..."
        cargo apk build --release --lib --target $target -p aurora-android
        if ($LASTEXITCODE -ne 0) { throw "cargo apk 构建失败（$target）" }

        # cargo-apk 对同一 apk_name 只写一个固定文件名，按 ABI 立即另存
        $builtApk = Join-Path $TargetDir "release\apk\aurora-desk-viewer.apk"
        $suffix = if ($abi -eq 'arm64') { 'arm64' } else { 'armeabi-v7a' }
        $outApk = Join-Path $distDir "aurora-desk-viewer-$suffix.apk"
        Copy-Item -LiteralPath $builtApk -Destination $outApk -Force

        & (Join-Path $buildTools 'apksigner.bat') verify $outApk | Out-Null
        if ($LASTEXITCODE -ne 0) { throw "APK 签名校验失败（$outApk）" }
        $size = [math]::Round((Get-Item -LiteralPath $outApk).Length / 1MB, 2)
        Write-Host "→ $outApk（$size MB，签名 OK）"
    }
}
finally {
    Pop-Location
}
