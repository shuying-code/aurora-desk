# Aurora Desk 平台支持

本文区分“代码路径存在”“自动测试覆盖”和“实机验证通过”。当前只有 Windows 完成真实采集、注入和 GUI 回环；macOS、Linux 不能写成已支持。

## 状态定义

- **Windows 本机已验证**：在 Windows 实机收到真实屏幕帧，并完成真实键鼠注入。
- **仅代码/单测**：代码路径存在或单元测试通过，但没有目标平台实机验收。
- **未验证**：没有目标平台记录。
- **受限**：平台机制决定能力只能部分可用。

## 总表

| 平台 | 采集 | 注入 | GUI | 当前状态 |
| --- | --- | --- | --- | --- |
| Windows 10/11 | `xcap` | `enigo` | `eframe/egui` | **本机已验证** |
| macOS 12+ | `xcap`，需「屏幕录制」授权 | `enigo`，需「辅助功能」授权 | 代码路径存在 | 未实机验证 |
| Linux X11 | `xcap` 代码路径 | `enigo` 代码路径 | 代码路径存在 | 未实机验证 |
| Linux Wayland | 需 portal，当前未适配 | 通常受限 | 代码路径存在 | 未实机验证 |
| 浏览器（Chromium / Firefox / Safari) | 不采集本机屏幕 | 页面事件经 relay 发给 host 的 `enigo`；移动端触摸/软键盘 | `/app` Web，可安装 PWA | Chromium 与 Firefox 已实测；iOS Safari/Android Chrome 安装与触摸未实机验收 |
| Android（手机 / Android TV） | 不支持（被控页隐藏） | 触摸经 egui/winit 走客户端协议 | `aurora-client` APK（arm64-v8a + armeabi-v7a） | 已交叉编译、签名并验证 APK；未真机安装验收 |
| iOS / iPadOS | 不支持原生 App | 走 Safari 的 `/app` | Web PWA「添加到主屏幕」 | 代码与打包就绪；未实机验收 |
| Linux ARM（SBC / 刷 Linux 的电视盒子、NAS） | `xcap` 代码路径 | `enigo` 代码路径 | headless host / relay | 有 aarch64/armv7 打包产物；未实机验收 |

`xcap 0.9.11`、`enigo 0.6.1`、`arboard 3.7.0`、`snow 0.10.0` 已在当前锁文件中解析并编译。依赖能编译不等于对应平台采集/注入可用。

多端控制方向的两条现实路线：

- **原生客户端**：`aurora-client` 是控制端（查看并操作被控设备）。Android 手机与 Android TV
  盒子安装 APK 后即可控制任何被控设备；被控端（采集+注入）目前只在桌面 OS 上提供，Android/iOS
  原生被控需要平台专属权限接口（MediaProjection / 屏幕录制），未实现。
- **Web/PWA**：relay 同源托管的 `/app` 已支持可安装 PWA、触摸拖动/长按右键/双指滚轮/捏合缩放
  与软键盘面板。iOS/iPadOS（Safari）与任何带浏览器的电视盒子是当前唯一可用的客户端形态。

## Windows 10/11

本次验证环境：Windows 11 专业版 `10.0.26200`，Rust `1.97.1`。

### 已验证

- 显示器：`id=65537`、`x=0`、`y=0`、`3840×2160`、`scale_factor=1.5`。
- 采集缩放目标：`1280×720`（`2026-12-04` 本轮 smoke）。
- 真实 JPEG：`45215` 字节；重连会话多分片帧为 `127051` 字节。
- 输入屏障延迟：`3 ms / 2 ms / 5 ms / 0 ms / 1 ms / 1 ms`。
- 鼠标：`(1340,948) -> (410,316)`，`moved=true`。
- `ShiftLeft`：按下 `true`、抬起 `true`。
- host 日志确认 pointer、mouse button、key Down/Up 注入。
- GUI 真实启动，连接页和被控页截图完成，密码已遮罩。

### 坐标语义

controller 发送的是“采集帧内归一化 `0.0..=1.0`”坐标。host 将它映射到显示器的逻辑桌面坐标：

```text
logical_width  = monitor.width  / scale_factor
logical_height = monitor.height / scale_factor
```

当前 `enigo` 在非 DPI-aware 进程中按 Windows 逻辑尺寸工作，因此不能把注入坐标描述成物理像素。`host` 已有 DPI 逻辑坐标单测；负显示器偏移也有单测。

### 限制

- 任务管理器等管理员窗口受 UIPI 保护：普通权限 host 无法直接注入键鼠。
  被控端默认在程序启动时通过 UAC 预启动隐藏的提权输入助手
  （Windows），授权后即可控制管理员窗口；运行期间不再请求 UAC。
  拒绝授权或 `--no-elevate-input` / 设置项关闭后保持普通权限注入。
- Windows `Win+L` 锁屏：同一次启动 UAC 会把 `aurora-secure-service.exe`
  安装到 `%ProgramFiles%\Aurora Desk` 并注册为 LocalSystem 自动启动服务。
  服务仅在真实锁屏状态、当前控制台会话和随机安装 token 校验通过后，启动
  `winsta0\Winlogon` 助手采集画面并注入键鼠；主控端可输入锁屏密码解锁。
  被控端关闭远程键鼠、会话不是主控制位或当前是 UAC 安全桌面时不会启动
  输入桥，也不会注入。
- UAC 安全桌面只显示状态提示，不开放远程键鼠，避免自动点击权限提升。
- 安全边界：安装 token 保存在 `%ProgramData%\Aurora Desk`，ACL 允许
  LocalSystem、Administrators 和当前用户读取；同一用户权限的恶意进程仍可
  读取 token 并请求锁屏助手。当前版本没有 Authenticode 签名，也没有对调用
  方二进制做签名校验，不能把该边界描述为“已完全防住同用户恶意软件”。
- 锁屏采集使用 GDI `BitBlt` + JPEG，和普通桌面的 WGC 路径独立；锁屏帧
  始终经 Noise 密封且不走 P2P 明文视频路径。远程锁屏功能仍需在目标
  Windows 版本上做真实 `Win+L` 验收。
- 本次只有 1 台显示器，多屏切换和多屏 DPI 映射未实机验收。
- `AURORA_MASK_SECRETS=1` 只用于截图遮罩，不是运行时秘密保护机制。

### 构建与测试

```powershell
cd F:\codex工作区\aurora-desk
$env:CARGO_TARGET_DIR = 'E:\Codex\2026-11-28\f-codex\work\aurora-build'
cargo check --workspace --offline
cargo test --workspace --offline
cargo fmt --all -- --check
```

本次结果：workspace 测试 165/165 全部通过、`cargo fmt --all -- --check` 通过。

## GPU 视频与旧设备

桌面 host 与原生客户端会在可执行文件旁或系统 PATH 中查找 FFmpeg。也可以在各端分别设置 AURORA_FFMPEG 为 FFmpeg 的绝对路径。设置 AURORA_FFMPEG=off 可强制使用 JPEG，适合对照测试或驱动兼容性排查。

H.264 码率上限默认 27 Mbps（为 30 Mbps 上行预留 TLS/WebSocket 余量），可在被控端用 AURORA_H264_MAX_BITRATE（单位 bit/s）随带宽调整。

两端共用同一套 GPU 枚举与自适应逻辑（`aurora-video`）：启动时先列出本机全部 GPU（Windows 走 DXGI、Linux 走 `/sys/class/drm`、macOS 为 VideoToolbox 单设备），随后按枚举结果调整硬件编解码探测顺序——主显示器所在显卡的厂商后端排在最前，其余厂商后端作为回退，Media Foundation 与 ARM/嵌入式路径保留在最后。多显卡场景下还会尽量把 FFmpeg 绑定到具体的适配器（如 `h264_amf -device N`，仅在当前 FFmpeg 支持该参数时启用），避免误选虚拟显示驱动或无驱动的适配器。

被控端启动时打印 GPU 列表到日志；`aurora-client host --list-gpus` 可直接输出检测到的 GPU 与最终的 H.264 编解码适配计划。控制端启动时同样记录 GPU 列表，解码器按枚举到的厂商调整顺序。

| 位置 | 优先尝试的硬件路径 |
| --- | --- |
| Windows host | 按枚举结果自适应：AMD→AMF、NVIDIA→NVENC、Intel→Quick Sync（主显卡厂商优先），Media Foundation 硬件编码兜底 |
| Windows 原生客户端 | D3D11VA、DXVA2 优先；枚举到 Intel/NVIDIA 时 Quick Sync、NVIDIA NVDEC/CUDA 提前，D3D12VA 兜底 |
| Linux host / 客户端 | host 尝试 VAAPI（绑定主显卡渲染节点）、NVENC（NVIDIA 桌面时提前）、QSV、AMF、V4L2M2M、RKMPP、OMX；客户端尝试 VAAPI、CUDA、QSV、V4L2M2M |
| macOS host / 客户端 | VideoToolbox |
| Web/PWA 客户端 | 安全上下文中的 WebCodecs，向浏览器请求优先硬件解码 |
| Android 原生客户端 | JPEG，继续使用原生 GPU 渲染路径 |

H.264 需要被控端和客户端共同协商。驱动、硬件或 FFmpeg 能力不足，以及编码或解码运行失败时，会自动使用 JPEG。H.264 帧可独立解码，发送及接收端可丢弃积压帧。采集和桌面渲染之间仍有像素复制，relay 只转发加密数据，无需 GPU。

## 浏览器（客户端与控制台）

### 已验证

- `aurora-relay` 同源控制台 `/admin`：Chromium/Edge 与 Firefox 161.0.1 均实测渲染、3 秒自动刷新、窄屏可用、无 console error、无完整房间码泄漏。
- 浏览器客户端 `/app`：Edge 与 Firefox 161.0.1 均完成 WASM 自检并收到真实 `1600×900` JPEG 帧；Edge 还验证了鼠标移动、左键 down/up、Shift down/up 真实注入和 35 秒静置不断线。
- 两个独立 Edge 进程同时打开控制台正常；桌面 + 浏览器两种客户端可连接不同 host 并行运行。
- Safari 未实机验收。

### 限制

- 浏览器客户端只支持 relay 数据面，不支持 P2P、剪贴板、文件传输和显示器选择；默认使用第一个显示器。
- 同一 host 可接入 1 个控制端及最多 3 个只读观看端。所有席位均需输入会话密码。
- WASM/JS 内存清零能力弱于桌面 Rust `Zeroizing`；密码输入框会在握手后清空，但不能宣称同等内存保障。
- 页面与 WASM 由 relay 同源提供；被攻陷的 relay 可以篡改前端代码。这是 Web 部署边界。

## macOS

### 需要的权限

- 「系统设置 -> 隐私与安全性 -> 屏幕录制」：允许读取屏幕。
- 「系统设置 -> 隐私与安全性 -> 辅助功能」：允许模拟键鼠。
- 权限变更后通常需要重启应用；签名、公证和打包方式会影响授权稳定性。

### 当前状态

- `xcap`/`enigo` 代码路径存在。
- 没有 macOS 实机采集、注入或 GUI 验证。
- 程序启动时集中请求屏幕录制与辅助功能权限；启动共享时只检查授权状态，
  不再向系统发起授权请求。仅共享屏幕时可关闭「允许远程键鼠」，CLI 对应
  `--no-input`。
- 受保护内容、DRM 窗口可能无法采集。
- 输入注入受辅助功能授权与安全输入限制。

因此只能写“代码路径存在、未验证”，不能写“支持 macOS”。

### 构建示例

```bash
$env:CARGO_TARGET_DIR = 'E:\Codex\2026-11-28\f-codex\work\aurora-build'
rustup target add aarch64-apple-darwin
cargo build --workspace --release --target aarch64-apple-darwin
```

该命令只是构建目标示例；未在 macOS 上运行验证。

## Linux

### X11

- `xcap` 代码路径存在，理论上可枚举/采集 X11 显示器。
- `enigo` 代码路径存在，理论上可通过 XTest 注入。
- 需要可访问的 `DISPLAY` 和桌面会话。键鼠坐标映射回 X11 屏幕像素；macOS 使用 Quartz 桌面点坐标。
- 当前没有 Linux 实机记录。

### Wayland

- 屏幕采集通常依赖 xdg-desktop-portal ScreenCast，需要用户授权。
- 当前键鼠后端使用 X11。Wayland 中启用远程键鼠会在注册会话前提示切换到 X11。仅看画面仍取决于当前桌面环境的采集能力。
- 当前没有 portal 适配代码，也没有 Wayland 实机记录。

### 构建依赖示例

```bash
sudo apt install libxcb1-dev libxrandr-dev libdbus-1-dev libpipewire-0.3-dev
cargo build --workspace --release
```

包名因发行版而异，需按实际构建错误调整；该命令未在当前环境执行。

## 平台功能矩阵

| 功能 | Windows | macOS | Linux X11 | Linux Wayland |
| --- | --- | --- | --- | --- |
| 显示器枚举 | 已验证（单屏） | 未验证 | 未验证 | portal 限制 |
| 屏幕采集 | 已验证 | 需授权，未验证 | 未验证 | 未适配 |
| 键鼠注入 | 已验证 | 需授权，未验证 | 未验证 | 通常受限 |
| 多显示器 | 逻辑已接通，未实机 | 未验证 | 未验证 | 受限 |
| 剪贴板文本 | 代码/单测通过，待双机验收 | 未验证 | 未验证 | 依赖 X11/Wayland，未验证 |
| 托盘/开机自启 | 未实现 | 未实现 | 未实现 | 未实现 |

## 验证记录要求

每个平台验收至少记录：

- 操作系统版本、桌面环境、Rust 与依赖版本。
- 采集到的显示器数量、分辨率、缩放因子。
- 是否收到真实 JPEG 帧及解码尺寸。
- 鼠标移动、按键按下/抬起是否被系统真实接收。
- 所需权限和授权步骤。
- GUI 截图（密码遮罩）和真实帧证据。
- 不含密码、PSK、屏幕内容或剪贴板内容的日志。

当前只有 Windows 满足上述记录要求。macOS 和 Linux 仍为空白。
