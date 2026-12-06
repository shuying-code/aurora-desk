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
| 浏览器（Chromium / Firefox） | 不采集本机屏幕 | 页面事件经 relay 发给 host 的 `enigo` | `/app` Web | Windows 本机已实测 Chromium 与 Firefox；Safari 未实测 |

`xcap 0.9.11`、`enigo 0.6.1`、`arboard 3.7.0`、`snow 0.10.0` 已在当前锁文件中解析并编译。依赖能编译不等于对应平台采集/注入可用。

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

- 锁屏、UAC 安全桌面和受保护视频可能无法采集或注入。
- 目标窗口以管理员权限运行时，普通权限 host 可能无法注入；需要匹配完整性级别。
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

本次结果：workspace 测试 126/126 全部通过、`cargo fmt --all -- --check` 通过。

## 浏览器（客户端与控制台）

### 已验证

- `aurora-relay` 同源控制台 `/admin`：Chromium/Edge 与 Firefox 161.0.1 均实测渲染、3 秒自动刷新、窄屏可用、无 console error、无完整房间码泄漏。
- 浏览器客户端 `/app`：Edge 与 Firefox 161.0.1 均完成 WASM 自检并收到真实 `1600×900` JPEG 帧；Edge 还验证了鼠标移动、左键 down/up、Shift down/up 真实注入和 35 秒静置不断线。
- 两个独立 Edge 进程同时打开控制台正常；桌面 + 浏览器两种客户端可连接不同 host 并行运行。
- Safari 未实机验收。

### 限制

- 浏览器客户端只支持 relay 数据面，不支持 P2P、剪贴板、文件传输和显示器选择；默认使用第一个显示器。
- 同一 host 同一时刻只允许 1 个 controller，不支持同一 host 多 controller。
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
- 没有屏幕录制/辅助功能授权的自动引导。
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
- 需要可访问的 `DISPLAY` 和桌面会话。
- 当前没有 Linux 实机记录。

### Wayland

- 屏幕采集通常依赖 xdg-desktop-portal ScreenCast，需要用户授权。
- 输入注入受合成器安全策略限制，很多环境不允许全局注入。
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
