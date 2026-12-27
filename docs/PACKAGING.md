# Aurora Desk 打包与产物矩阵

本文描述多端发布产物的构成、构建方式、安装方式和签名现状。打包工程化不等于
目标平台实机验证：目前只有 Windows 完成真实采集、注入与 GUI 回环（见
[PLATFORM.md](PLATFORM.md)）。macOS/Linux/Android/iOS 的产物是"可以构建、
按代码路径运行"，实机验收状态以 PLATFORM.md 为准。

## 产物矩阵

| 目标端 | 产物 | 架构 | 定位 |
| --- | --- | --- | --- |
| Windows 10/11 | `aurora-server-windows-x64.zip` / `aurora-client-windows-x64.zip` | x86_64 | 服务端 / 客户端分开发包，已本机验证 |
| Windows ARM64 | `aurora-server-windows-arm64.zip` / `aurora-client-windows-arm64.zip` | aarch64 | 实验性变体，编译失败不阻塞发布（Job 标注告警） |
| macOS 12+ | `aurora-server-macos-universal.tar.gz` / `aurora-client-macos-universal.tar.gz` | universal（x86_64 + arm64） | GUI 为客户端包内的 `Aurora Desk.app` bundle（ad-hoc 签名）；需屏幕录制/辅助功能授权，未实机验证 |
| Linux X11 | `aurora-server-linux-x64.tar.gz` / `aurora-client-linux-x64.tar.gz` | x86_64 | 同上；X11 代码路径，未实机验证 |
| Linux x64（静态 musl） | `aurora-server-linux-x64-musl.tar.gz` | x86_64（静态链接） | 服务端包，可直接搬到无 glibc 的最小发行版 / 容器外运行 |
| Linux ARM（SBC/树莓派/刷 Linux 的电视盒子与 NAS） | `aurora-server-linux-arm64.tar.gz`、`aurora-server-linux-armv7.tar.gz` | aarch64 / armv7 | 服务端包，relay + p2p 常驻设备的首选（无头场景） |
| Linux ARM 客户端（实验性） | `aurora-client-linux-arm64.tar.gz`、`aurora-client-linux-armv7.tar.gz` | aarch64 / armv7 | 交叉编译 GUI（host / probe 为子命令）；缺 arm 交叉 GUI 库则缺席，不阻塞发布 |
| Android 手机 / Android TV 盒子 | `aurora-desk-viewer-arm64.apk`、`aurora-desk-viewer-armeabi-v7a.apk` | arm64-v8a / armeabi-v7a | controller 端（查看并控制其他设备），不能作为被控端 |
| iOS / iPadOS / 任意带浏览器的电视盒子 | `aurora-web-mobile.zip`（PWA） | 浏览器 | Safari「添加到主屏幕」安装，浏览器 controller |
| 服务器 / NAS | `ghcr.io/<owner>/<repo>/aurora-server:latest` | linux/amd64 + linux/arm64 | relay 常驻服务，含同源 Web 控制台与 `/app` |

服务端包 = `aurora-server`（内嵌 Web 控制台、浏览器客户端与 P2P rendezvous）；
ARM 服务端包额外附 `aurora-p2p-probe`，便于在无头设备上诊断 NAT 打洞连通性。
客户端包只包含一个 `aurora-client`（桌面 GUI）：被控端与 P2P 诊断分别通过
`aurora-client host` / `aurora-client probe` 子命令启动，不再单独发布
host / probe 可执行文件。ARM 客户端包为实验变体，交叉编译缺库时缺席但不影响其余产物。

所有 artifacts 由 [.github/workflows/release.yml](../.github/workflows/release.yml)
以 workflow_dispatch 手动触发（无需任何输入）。release tag 使用 `vMM.mm.pp`
格式，从 `v00.00.01` 开始逐次 +1，末段逢 10 进位到上一段；历史版本取 git tag
与 ghcr 镜像 tag 中的最大值，release job 汇总统一定稿并生成
`SHA256SUMS.txt`。Windows/macOS/Linux 包与 Docker 镜像内的 relay 都会在打包前重建
`aurora-web-core` WASM 再编译，避免内嵌过期的浏览器客户端。

## 构建

### CI（推荐）

GitHub Actions 手工触发 `Release Build`（点击 Run workflow 即可，无需填写任何
参数），等待 windows / windows-arm64 / macos / linux-x64 / linux-musl-x64 /
linux-arm64 / linux-armv7 / android / web / docker + release 各 job 完成。
`windows-arm64`、`linux-musl-x64` 与 ARM 客户端步骤为实验变体，标记
`continue-on-error`：能编译则产物进发布，失败仅缺该变体、不阻塞发布。
为控制总耗时（此前 arm QEMU 模拟编译可拖到 2 小时以上并超时）：

- 所有编译任务带 `Swatinem/rust-cache` 缓存；除代码改动后首次全量编译外，
  重复打包只有工作区自身 crate 需要重编。
- `linux-arm64` / `linux-armv7` 改为在 x64 runner 上交叉编译
  （`aarch64-unknown-linux-gnu` / `armv7-unknown-linux-gnueabihf`），
  编译时间从 2 小时以上降到几分钟。
- X64 平台分 `aurora-server-*` / `aurora-client-*` 两个包；ARM 只出服务端包，
  内容为 `aurora-server` + `aurora-p2p-probe`：
  ARM 定位是无头 relay 常驻设备
  （NAS/电视盒子/服务器），被控端（`aurora-client host`）依赖 xcap/enigo
  （X11/Wayland/pipewire 系统库）难以可靠交叉编译，且无头设备也用不到屏幕采集；
  主控端 GUI `aurora-client` 同样跳过，由 Windows/macOS/Android/浏览器承担。
- `docker` 镜像不再在 buildx + QEMU 里重编 relay，改用
  `linux-x64` / `linux-arm64` 已编译的 relay 二进制按架构拼装
  （见 `docker/Dockerfile.release`）。

### 本机

Windows（PowerShell）：

```powershell
$env:CARGO_TARGET_DIR = 'E:\Codex\2026-11-28\f-codex\work\aurora-build'  # 可选
cargo build --workspace --release --offline
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\build-web-core.ps1
cargo build -p aurora-server --release --offline
```

Windows 分仓打包（服务端 / 客户端两个独立 zip）：

```powershell
$env:CARGO_TARGET_DIR = 'E:\Codex\2026-11-28\f-codex\work\aurora-build'  # 可选，F 盘空间紧张时建议
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\build-all-split.ps1
```

- `dist\aurora-server-windows-x64.zip`：服务端，`aurora-server.exe`（内嵌 Web 控制台、
  浏览器客户端与 P2P rendezvous）。
- `dist\aurora-client-windows-x64.zip`：客户端，包含 `aurora-client.exe`
  和 `aurora-secure-service.exe`（控制端 GUI；被控端用
  `aurora-client.exe host ...`，P2P 诊断用 `aurora-client.exe probe ...`）。
  `aurora-secure-service.exe` 必须与客户端放在同一目录；程序启动时的 UAC
  授权会把它安装到 `%ProgramFiles%\Aurora Desk` 并注册 LocalSystem 服务，
  用于 `Win+L` 锁屏画面与密码输入。缺少该文件时锁屏远程输入不可用。

WASM 已是最新时可加 `-SkipWebCore` 跳过重建。

Android（本机已具备 NDK/SDK 时）：

```powershell
$env:CARGO_TARGET_DIR = 'E:\Codex\aurora-android-build'   # 建议放 E 盘，避开 F 盘空间
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\build-android.ps1 -Abi all
# APK 输出到 dist\android\
adb install dist\android\aurora-desk-viewer-arm64.apk
```

脚本自动探测 SDK/NDK/JDK（本机验证 NDK r26 可用），缺失开发 keystore 时自动生成；
`aurora-client/android/aurora-desk.jks` 被 `*.jks` 规则 ignore，CI runner
每次重新生成。开发 keystore 密码 `aurora-desk-dev` 只用于测试签名，正式发布
必须替换为私有 release keystore（生成与重签步骤见下文）。

Web PWA bundle：

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\build-web-core.ps1
Compress-Archive -Path .\crates\aurora-server\assets\* -DestinationPath .\dist\aurora-web-mobile.zip -Force
```

Linux（x64 本机或 qemu 模拟的 arm 容器）：

```bash
bash scripts/ci-build-linux.sh linux-arm64   # 平台后缀；产出 aurora-server-/aurora-client- 包
```

Docker 多架构镜像（需要 buildx + qemu）：

```bash
docker buildx build --platform linux/amd64,linux/arm64 \
  -t ghcr.io/<owner>/<repo>/aurora-server:latest -f docker/Dockerfile .
```

## 安装与运行

### Windows

解压 `aurora-client-windows-x64.zip` 后直接运行 `aurora-client.exe`（控制端）；
同一目录的 `aurora-secure-service.exe` 不要删除，锁屏/管理员输入依赖它。
被控端用 `aurora-client.exe host ...`，P2P 诊断用 `aurora-client.exe probe ...`；
`aurora-server-windows-x64.zip` 是服务端包，内含 `aurora-server.exe`。
二进制未签名，SmartScreen 可能拦截，需手动"仍要运行"。

### macOS

```bash
tar -xzf aurora-server-macos-universal.tar.gz
tar -xzf aurora-client-macos-universal.tar.gz
chmod +x aurora-server-macos-universal/* aurora-client-macos-universal/*
xattr -dr com.apple.quarantine aurora-client-macos-universal  # 未公证产物的临时放行
```

控制端通过 `aurora-client-macos-universal/Aurora Desk.app` 运行（`.app` bundle 与
ad-hoc 签名可让 macOS 的屏幕录制/辅助功能授权稳定绑定到应用）；客户端包只含这一个
可执行文件，headless 被控端用 `Aurora Desk.app/Contents/MacOS/aurora-client host ...`，
P2P 诊断用同目录下的 `aurora-client probe ...`；`aurora-server` 在服务端包。
首次启动会集中请求「屏幕录制」与「辅助功能」权限，授权后重启应用；
运行期间不会再次请求这两项授权。未用 Developer ID 签名未公证，替代分发的安装体验不可承诺。

### Linux

解压 `aurora-client-linux-*.tar.gz` / `aurora-server-linux-*.tar.gz` 后直接运行；
X11 会话下 host/客户端按代码路径可用。Wayland 采集需
xdg-desktop-portal，当前未适配；armv7/arm64 包在 glibc 与脚本中声明的
-dev 包同源发行版上可用。

### Android 手机 / Android TV

```bash
adb install aurora-desk-viewer-arm64.apk     # 手机（arm64）
adb install aurora-desk-viewer-armeabi-v7a.apk   # 老设备/部分盒子
```

Android TV 盒子通常没有应用商店上架，可用 `adb connect <盒子IP>` 走 ADB 安装，
或用 U 盘拷贝 APK 后安装。APK 定位是 controller 端：装上后从手机/电视控制
运行 Windows/macOS/Linux host 的设备；Android 设备本身不作为被控端。
APK 已声明 `LEANBACK_LAUNCHER`，sideload 后出现在 TV 主屏。TV 遥控器方向键/
确定键到远控输入的映射待真机验收。

### iOS / iPadOS

没有原生 App。用 Safari 打开 `https://<relay 域名>/app`，点击分享 →
「添加到主屏幕」安装 PWA。之后以独立全屏方式打开，体验接近原生，
但仍受限于浏览器的 WASM 与权限边界（无 P2P、剪贴板、文件传输）。

### Docker relay

```bash
docker run -d --name aurora-server --restart unless-stopped \
  -p 127.0.0.1:8765:8765 \
  -e AURORA_P2P_BIND=0.0.0.0:8766 \
  ghcr.io/<owner>/<repo>/aurora-server:latest
```

relay 自身不终止 TLS，公网必须放在 Caddy/Nginx 后面并只发布
`127.0.0.1:8765`。UDP `8766` 仅在需要 P2P rendezvous 时放行。
镜像默认 `AURORA_BIND=0.0.0.0:8765`（容器内），带 `/health` 健康检查，
非 root 运行。多架构镜像可在 amd64 服务器与 arm64 的 NAS/盒子直接 pull。

## 签名、公证与分发现状

| 平台 | 状态 |
| --- | --- |
| Windows | 未代码签名。SmartScreen 提示是预期行为；正式分发需 OV/EV 证书 + signtool |
| macOS | 未签名未公证。Gatekeeper 需手动放行；正式分发需 Developer ID 签名 + notarytool 公证 |
| Android | CI 优先用 `ANDROID_KEYSTORE_BASE64` + `ANDROID_KEYSTORE_PASSWORD` Secret 签名；未配置时 dev keystore 兜底（产物不可覆盖升级） |
| Linux | 无签名/无 deb/rpm/AppImage，当前为 tar.gz 裸包 |
| Docker | ghcr.io 摘要可验证（`docker buildx imagetools inspect`），未做 cosign |

Android 发布签名：CI 优先使用仓库 Secrets `ANDROID_KEYSTORE_BASE64`（JKS 文件的
base64）与 `ANDROID_KEYSTORE_PASSWORD` 签名，两个 Secret 通过
`CARGO_APK_RELEASE_KEYSTORE` / `CARGO_APK_RELEASE_KEYSTORE_PASSWORD` 环境变量传给 cargo-apk，
保证每个 release 签名密钥一致、已装用户可覆盖升级。未配置 Secret 时 CI 用一次性
dev keystore 签名，产物不能覆盖安装到此前的版本。生成固定 release keystore 示例
（JDK 17）：

```powershell
keytool -genkeypair -v -keystore aurora-release.jks -alias aurora `
  -keyalg RSA -keysize 4096 -validity 10950 -storepass <强密码>
[Convert]::ToBase64String([IO.File]::ReadAllBytes('aurora-release.jks')) | Set-Content aurora-release.b64
```

把 `aurora-release.b64` 内容与 `<强密码>` 分别存入 Repository Secrets
`ANDROID_KEYSTORE_BASE64`、`ANDROID_KEYSTORE_PASSWORD`。手动重签示例：

```powershell
$bt = 'C:\Android\sdk\build-tools\34.0.0'
& $bt\zipalign.exe -f 4 .\app-unsigned.apk .\app-aligned.apk
& $bt\apksigner.bat sign --ks aurora-release.jks --ks-key-alias aurora --out app-signed.apk app-aligned.apk
& $bt\apksigner.bat verify --print-certs app-signed.apk
```

`cargo apk` 的环境变量签名优先于 `[package.metadata.android.signing.release]`；
该 stanza 仅保留 dev 签名兜底（keystore 不入库，见 `.gitignore` 的 `*.jks`）。

## 已知限制

- iOS 无原生 App；PWA 受 Safari/WASM 边界限制（无 P2P、剪贴板、文件传输）。
- Android APK 是 controller 端；把 Android 设备作为被控端需要
  MediaProjection + 无障碍服务，属新工作项。
- Linux Wayland 采集与全局注入未适配；macOS 权限引导未实现。
- 无自动更新、无 delta 升级、无 installers（msi/dmg/deb）。
- 跨公网、弱网、真机多端互联尚未实机验收；打包通过不代表平台能力已验证。
