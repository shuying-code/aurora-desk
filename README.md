# Aurora Desk

Aurora Desk 是一个 Rust 远程桌面项目，目标形态是单个桌面应用同时提供「连接远程」「允许被控」「设置」三个入口。`0.1.0` 已在 Windows 本机跑通一条真实核心闭环：中继配对、被控端屏幕采集、JPEG 帧传输、主控端显示、键鼠回注和错误密码拒绝均有对应实现或可复现验证。

这不是生产版，也不是“完整支持 Windows/macOS/Linux”。当前真实实机验证只在 Windows 完成；macOS 和 Linux 只保留了跨平台代码路径，尚未验收。

## 现在能做到什么

- 单应用三页：`连接远程`、`允许被控`、`设置`；`允许被控`页已接 `HostSession`，可直接启动真实采集与共享。
- 被控端使用 `xcap` 采集真实显示器，缩放后编码为 JPEG，经 `FrameChunk` 分片发送。
- 中继使用 WebSocket `/ws`，只转发 Noise 密文；有房间配对、1 host + 1 controller 限制、房间寿命/空闲清理、消息大小上限和连接级令牌桶限流。
- 主控端完成 Noise initiator 握手、GUI 显示真实远端画面，并把鼠标、滚轮、键盘事件回传给被控端。
- `enigo` 在 Windows 上完成真实鼠标移动和 Shift 按下/抬起验证；不是只记录事件的测试后端。
- 会话码只负责寻址；密码独立生成，自动密码 16 位、最低 12 位，拒绝纯数字和低多样性密码。
- `Noise_XXpsk3_25519_ChaChaPoly_BLAKE2s` 端到端加密；PSK 由密码和会话码经 Argon2id 派生，relay 不持有密码或 PSK。

## 状态分层

### 已实现并自动测试

| 范围 | 说明 |
| --- | --- |
| `aurora-proto` 协议与密码学 | 14 个测试，覆盖会话码/密码、Argon2id、Noise 握手、错误密码失败、帧重组、路径净化等 |
| relay 房间与转发 | 6 个测试，包含真实 WebSocket 生命周期、加入/满房、密文 payload 转发、持续视频分片不被限流 |
| host 采集/编码/输入映射/CLI | 13 个测试，包含负显示器偏移、DPI 逻辑坐标映射、JPEG 下采样、按键日志脱敏、密码掩码和密码来源互斥 |
| client 设置/输入/传输 | 9 个测试，覆盖设置钳制、按键映射、可打印快捷键、AltGr、重连帧序号、relay URL |
| workspace 质量门 | `cargo check --workspace --offline`、`cargo test --workspace --offline`、`cargo fmt --all -- --check` 均通过 |

### 已在 Windows 本机真实回环验证

- relay 监听 `127.0.0.1:18765`，host 采集到 `id=65537`、`3840×2160`、`scale_factor=1.5` 的显示器。
- 控制端收到真实 `1600×900` JPEG 帧，大小 `224263` 字节；保存的远端帧 PNG 为 `1600×900`。
- 输入往返屏障延迟记录为 `5 ms / 4 ms / 2 ms / 0 ms / 1 ms / 1 ms`。
- 鼠标真实移动 `(1995,1035) -> (409,317)`，`moved=true`；`ShiftLeft` 按下 `key_injected=true`，抬起 `key_released=true`。
- 可打印组合键真实生效：`Ctrl+C` 的 `ctrl_c_down=true`、`ctrl_c_released=true`。
- host 日志确认 pointer、mouse button、key Down/Up 均已注入，且只记录 `kind` 与字符数，不写按键文本。
- GUI 已真实启动并截图；截图密码用 `AURORA_MASK_SECRETS=1` 遮罩。截图是连接页/被控页，真实远端帧由 smoke 单独保存。

### 已实现但仅代码/单测，未跨平台实机

- macOS 和 Linux 的 `xcap`/`enigo` 路径；未做 macOS/Linux 实机验证，不能写成“已支持”。
- 多显示器选择逻辑已接通：`QualityUpdate.monitor_id` 会切换采集目标；本机只有 1 台显示器，未做多屏实机验收。
- 客户端 `wss://` + rustls 证书校验路径；relay 自身没有 TLS 终止，公网必须放在 TLS 反向代理后。
- relay 断线后的连接级重连：host 最多尝试 5 次、client 指数退避并重新握手；认证后的心跳超时判定仍需补齐。

### 未实现

- 剪贴板同步、文件传输、音频、录屏、托盘、开机自启、权限管理。
- 按房间码/来源统计的在线密码失败限速或锁定；当前只有每连接令牌桶，不是密码尝试锁定。
- tile/变化区域差分；当前每帧发送整帧 JPEG。
- macOS 屏幕录制/辅助功能授权的自动引导；Linux Wayland portal 适配。
- 安装包、代码签名、公证、自动更新。

## 最近验证

核对日期：`2026-11-28`，Windows 11 `10.0.26200`，Rust `1.97.1`。

```text
cargo check --workspace --offline
  -> 通过；仅本机 LNK4044 链接器选项警告，0 个项目代码警告

cargo test --workspace --offline
  -> 全部通过：proto 14、relay 6、host 13、client 9（42/42）

cargo fmt --all -- --check
  -> 通过
```

真实回环证据：

```text
E:\Codex\2026-11-28\_coord\artifacts\aurora-desk\s1-final-6\evidence.txt
E:\Codex\2026-11-28\_coord\artifacts\aurora-desk\s1-final-6\aurora-remote-frame.png
E:\Codex\2026-11-28\f-codex\outputs\aurora-gui-connect.png
E:\Codex\2026-11-28\f-codex\outputs\aurora-gui-share.png
E:\Codex\2026-11-28\_coord\artifacts\aurora-desk\s1-final-6\aurora-remote-frame.png
```

源码快照（无 `.git`）由 `coord.py snapshot` 生成，哈希写入 `s1-final-6/evidence.txt` 与 QA 交接单。

## 架构

```mermaid
flowchart LR
    C["Controller GUI<br/>连接远程"] -->|"WebSocket + JSON<br/>Create / Join / Payload"| R["Aurora Relay<br/>只转发密文"]
    H["Host<br/>xcap 采集 + enigo 注入"] -->|"WebSocket + JSON<br/>Create / Join / Payload"| R
    C <-->|"Noise XXpsk3<br/>端到端加密"| H
```

relay 负责房间配对和密文转发，不参与 Noise 握手。controller 与 host 在 relay 之上完成 Noise 握手，之后每个 `payload` 是一条完整的 Noise transport message。详细契约见 [PROTOCOL.md](docs/PROTOCOL.md)。

运行顺序：

1. host 生成会话码和独立密码，向 relay 注册房间。
2. 用户通过可信渠道把会话码和密码交给控制方。
3. controller 加入同一房间，作为 Noise initiator 发起握手。
4. host 采集屏幕，按 `FrameChunk` 分片发送 JPEG；controller 重组、解码并显示。
5. controller 发送 `ControlMessage`；host 校验并注入。

## 快速开始

### 前置条件

- Windows 10/11 桌面会话；当前实机为 Windows 11 `10.0.26200`。
- Rust 清单最低版本为 `1.85`；本次验证使用 `rustc 1.97.1`。
- 本机回环使用 `ws://127.0.0.1:8765` 或其它回环端口；跨主机/公网必须使用 `wss://` 并配置 TLS 反向代理。
- 项目目录不要保留 `target`。F 盘空间紧张时，把构建目录放到其它盘：

```powershell
cd F:\codex工作区\aurora-desk
$env:CARGO_TARGET_DIR = 'E:\Codex\2026-11-28\f-codex\work\aurora-build'
```

### 质量门

```powershell
$env:CARGO_TARGET_DIR = 'E:\Codex\2026-11-28\f-codex\work\aurora-build'
cargo check --workspace --offline
cargo test --workspace --offline
cargo fmt --all -- --check
```

### 本机 relay + host + smoke 回环

终端 1，启动 relay。relay 读取 `AURORA_BIND`，没有 `--bind` 参数：

```powershell
$env:CARGO_TARGET_DIR = 'E:\Codex\2026-11-28\f-codex\work\aurora-build'
$env:AURORA_BIND = '127.0.0.1:18765'
$env:AURORA_MAX_ROOMS = '32'
cargo run -p aurora-relay --offline
```

终端 2，启动 host。默认只打印会话码和掩码密码；本机需要完整密码配对时，显式加 `--show-password`，且不要把该输出贴到公开日志或截图。密码推荐用 `--password-stdin`（从 stdin 读一行）或 `--password-file <仅本人可读的文件>` 传入；`--password <值>` 会出现在进程命令行，不建议使用，程序会在 stderr 警告：

```powershell
$env:CARGO_TARGET_DIR = 'E:\Codex\2026-11-28\f-codex\work\aurora-build'
'<配对密码>' | cargo run -p aurora-host --offline -- --relay ws://127.0.0.1:18765 --password-stdin --quality 72 --max-width 1600 --fps 20
```

终端 3，用 `aurora-smoke` 连接并验证真实帧与输入。把 host 输出的会话码和密码填进环境变量，不要把真实值提交到仓库：

```powershell
$env:CARGO_TARGET_DIR = 'E:\Codex\2026-11-28\f-codex\work\aurora-build'
$env:AURORA_CODE = '<host 输出的会话码>'
$env:AURORA_PASSWORD = '<完整密码；需要时用 --show-password 获取，或直接用安全方式传入>'
cargo run -p aurora-client --bin aurora-smoke --offline -- `
  --relay ws://127.0.0.1:18765 `
  --output E:\Codex\2026-11-28\f-codex\outputs\aurora-smoke-frame.png `
  --timeout 30
```

`aurora-smoke` 会保存真实帧 PNG，验证鼠标移动和 `ShiftLeft` 注入；失败时以非零状态退出。它支持 `--relay`、`--code`、`--password`、`--output`、`--timeout`，也支持 `AURORA_RELAY`、`AURORA_CODE`、`AURORA_PASSWORD`、`AURORA_SMOKE_OUTPUT`。

### GUI

```powershell
$env:CARGO_TARGET_DIR = 'E:\Codex\2026-11-28\f-codex\work\aurora-build'
cargo run -p aurora-client --offline
```

GUI 是单应用三页：`连接远程`、`允许被控`、`设置`。`允许被控`页的「启动被控」会启动真实 `HostSession`，不是只生成占位卡片。截图时可用：

```powershell
$env:AURORA_START_PAGE = 'share'   # connect | share | settings
$env:AURORA_MASK_SECRETS = '1'     # 只用于截图遮罩密码
cargo run -p aurora-client --offline
```

## 功能矩阵

| 功能 | 状态 | 说明 |
| --- | --- | --- |
| relay 房间配对与密文转发 | Windows 已实测 | `/ws`、`/health`、1 host + 1 controller、真实 WebSocket 测试 |
| 被控端屏幕采集与 JPEG | Windows 已实测 | `xcap` 真实采集；采集在线程 + 有界 channel 中运行 |
| 主控端 GUI 查看 | Windows 已实测 | 真实帧解码、纹理更新、显示器切换、画质/帧率设置 |
| 键鼠注入 | Windows 已实测 | `enigo` 真实移动与 Shift 按下/抬起 |
| 会话码 + 独立密码 | 已测试并实测 | 协议层 14 测试；真实闭环使用独立密码 |
| 断线重连 | 部分实现 | host 最多 5 次、client 指数退避重连并重新握手；认证后心跳超时判定未完成 |
| 多显示器选择 | 部分验证 | `monitor_id` 切换逻辑已接通；只有 1 台显示器实机测过 |
| 画质/帧率手动设置 | 已实现 | 手动参数可用；没有基于队列/带宽的自适应算法 |
| 在线密码失败锁定 | 未实现 | 当前只有连接级令牌桶，不是按房间的失败计数 |
| tile/变化区域更新 | 未实现 | 每帧整帧 JPEG；接受 WebSocket/TCP 队头阻塞 |
| 剪贴板 | 未实现 | 有消息定义；GUI 开关当前标注“尚未实现” |
| 文件传输 | 未实现 | 只有路径净化函数与测试，传输流程不可用 |
| 音频、录屏、托盘、自启、权限管理 | 未实现 | 见 [ROADMAP.md](docs/ROADMAP.md) |
| macOS/Linux | 未实机验证 | 只有代码路径，不能宣称已支持 |
| 安装包、签名、公证、自动更新 | 未实现 | 见 [ROADMAP.md](docs/ROADMAP.md) |

## 安全要点

- 会话码只用于找到房间，本身不提供机密性，不能替代密码。
- 密码至少 12 个字符；自动生成 16 位混合字符，不用 6 位数字。
- controller 与 host 使用 `Noise_XXpsk3_25519_ChaChaPoly_BLAKE2s`；PSK 由密码和会话码经 Argon2id 派生。
- relay 只看到房间码、密文长度、时序和连接元数据，不能解密 `payload`。
- relay 当前限制：单房间 2 人、单条 WebSocket 消息 2 MiB、单条 payload 768 KiB、每连接 16 MiB/s（突发 24 MiB）按字节限流、最多 512 个房间；房间寿命 12 小时、无 controller 时 10 分钟空闲清理。出站队列满时用背压等待，不静默丢弃密文。
- 当前没有按房间码/来源统计的失败尝试锁定，不能把连接级速率限制当成密码暴力破解防护。
- 公网必须使用 `wss://` 并校验证书；relay 自身不做 TLS 终止，需由 Caddy/Nginx 等反向代理终止 TLS。
- 日志不得记录密码、PSK、会话密钥、屏幕内容或剪贴板内容。host CLI 默认只打印掩码密码；`--show-password` 才会输出完整值，该输出同样不得贴到公开日志。
- 文件接收路径净化函数已测试，但文件传输未实现；不能把“函数存在”当成“文件传输可用”。

详见 [SECURITY.md](docs/SECURITY.md)。

## 平台支持

| 平台 | 采集 | 注入 | 当前验证状态 |
| --- | --- | --- | --- |
| Windows 10/11 | `xcap` | `enigo` | 唯一完成真实采集/注入/GUI 回环验证的平台 |
| macOS | 需「屏幕录制」授权 | 需「辅助功能」授权 | 未实机验证 |
| Linux X11 | 代码路径存在 | 代码路径存在 | 未实机验证 |
| Linux Wayland | 需 portal 适配 | 通常受限 | portal 未实现，未实机验证 |

Windows 上锁屏、UAC 安全桌面和受保护视频可能无法采集或注入；管理员窗口可能需要匹配完整性级别。坐标语义是“采集帧内归一化 0..1”，host 再映射到 DPI 缩放后的逻辑桌面坐标；不要描述为物理像素。详见 [PLATFORM.md](docs/PLATFORM.md)。

## 目录结构

```text
aurora-desk/
├─ Cargo.toml
├─ Cargo.lock
├─ README.md
├─ docs/
│  ├─ PROTOCOL.md
│  ├─ SECURITY.md
│  ├─ ARCHITECTURE.md
│  ├─ ROADMAP.md
│  ├─ PLATFORM.md
│  └─ TESTING.md
└─ crates/
   ├─ aurora-proto/           # 协议、Noise、Argon2id、分片、路径净化
   ├─ aurora-relay/           # WebSocket 房间中继
   ├─ aurora-host/            # xcap 采集、JPEG、enigo、HostSession
   └─ aurora-client/          # egui 单应用 GUI、controller session、aurora-smoke
```

## 已知限制

- macOS/Linux 未实机验证；Wayland portal 未实现。
- 认证后的 30 秒心跳超时判定尚未接入；重连在连接失败路径可用，但不能描述为完整链路健康判定。
- `FrameAssembler` 尚未校验同一 `seq` 各分片的元数据一致性；`sweep` 已提供但 client 尚未驱动 2 秒重组超时。
- GUI 的剪贴板开关默认值当前仍为 `true`，但同步功能未实现；不能据此宣称剪贴板已默认保护。
- 无按房间失败尝试限速/锁定；无 tile 差分；无自适应码率。
- GUI 截图展示的是连接页和被控页，真实远端画面由 `aurora-smoke` 保存的 PNG 单独证明。

## 授权

项目计划采用非商业授权：允许个人学习、研究和非商业使用；商业使用、托管服务或再分发需获得单独书面许可。当前 Cargo 元数据仍是 `license = "MIT"`，且仓库没有 `LICENSE` 文件；正式发布前必须补齐授权文本并与本条说明保持一致。

## 文档

- [协议契约](docs/PROTOCOL.md)
- [安全模型](docs/SECURITY.md)
- [架构设计](docs/ARCHITECTURE.md)
- [路线图](docs/ROADMAP.md)
- [平台支持](docs/PLATFORM.md)
- [测试与验收](docs/TESTING.md)
