# Aurora Desk 测试与验收

本文给出 `0.1.0` 的可复现测试步骤和当前验收结论。原则：没运行过的验证不写成通过；GUI 截图不能替代真实远端帧；协议函数有单测不等于文件传输或剪贴板可用。

## 1. 当前结论

核对时间：`2026-11-28`。环境：Windows 11 `10.0.26200`，`rustc 1.97.1`，`cargo 1.97.1`。

| 检查 | 结果 |
| --- | --- |
| `cargo check --workspace --offline` | 通过；0 个项目代码警告，仅本机 LNK4044 链接器选项警告 |
| `cargo test --workspace --offline` | 通过：proto 14、relay 6、host 13、client 9（42/42） |
| `cargo fmt --all -- --check` | 通过 |
| 真实 relay + host + controller 回环 | 通过（Windows 本机） |
| 真实鼠标/键盘注入 | 通过（Windows 本机） |
| GUI 启动与三页截图 | 通过（Windows 本机） |
| 错误密码真实握手拒绝 | 通过 |
| macOS/Linux 实机测试 | 未执行 |
| 剪贴板、文件传输 | 未实现，不验收 |

本次构建必须使用独立构建目录，避免占用紧张的 F 盘：

```powershell
cd F:\codex工作区\aurora-desk
$env:CARGO_TARGET_DIR = 'E:\Codex\2026-11-28\f-codex\work\aurora-build'
```

## 2. 单元与集成测试

### 2.1 全量质量门

```powershell
$env:CARGO_TARGET_DIR = 'E:\Codex\2026-11-28\f-codex\work\aurora-build'
cargo fmt --all -- --check
cargo check --workspace --offline
cargo test --workspace --offline
```

测试计数：

```text
aurora-proto   14 passed
aurora-relay    6 passed
aurora-host    13 passed
aurora-client   9 passed
```

`LNK4044: 无法识别的选项 /fuse-ld=lld` 来自本机 `rustflags` 环境，不是项目代码警告；本次 `cargo check --workspace --offline` 没有项目代码警告。`cargo test` 仍可能打印该链接器环境警告。

### 2.2 按 crate 运行

```powershell
$env:CARGO_TARGET_DIR = 'E:\Codex\2026-11-28\f-codex\work\aurora-build'
cargo test -p aurora-proto --offline
cargo test -p aurora-relay --offline
cargo test -p aurora-host --offline
cargo test -p aurora-client --offline
```

覆盖内容：

- 会话码生成、规范化、字符集与错误长度。
- 密码 12 位下限、16 位生成、纯数字/低多样性拒绝。
- Argon2id PSK 的确定性、密码绑定与会话码绑定。
- `Noise_XXpsk3` 相同密码握手、密文往返、错误密码失败。
- `FrameChunk` 重组、乱序拒绝、4 个 inflight 上限、超时清理。
- 控制消息 bincode 往返与 16 KiB 上限。
- relay JSON base64、错误 JSON 无重复 `type` 键。
- relay 创建/加入房间、重复创建、满房、无效码、按字节限流，以及真实 WebSocket 生命周期与 payload 转发。
- 文件名穿越、绝对路径、Windows 保留名、NUL、符号链接目标与重名。
- host 负显示器偏移、DPI 逻辑坐标映射、JPEG 下采样。
- client 设置钳制、relay URL、按键映射、修饰键事件、状态判定。

仍未自动覆盖：

- 认证后的 30 秒心跳超时与断线重连成功路径。
- 多显示器实机切换（本机只有 1 台显示器）。
- macOS/Linux 采集和注入。
- 剪贴板与文件传输（功能未实现）。

## 3. 真实回环步骤

真实闭环组成：

```text
本机 relay
  + aurora-host：xcap 真实采集 + JPEG + FrameChunk + Noise responder + enigo
  + aurora-smoke：Noise initiator + 帧解码 + PNG 保存 + 鼠标/键盘注入验证
```

推荐使用回环端口 `18765`。所有终端都先设置 `CARGO_TARGET_DIR`。

### 3.1 启动 relay

relay 读取环境变量 `AURORA_BIND`，没有 `--bind` 或 `--listen` 参数：

```powershell
$env:CARGO_TARGET_DIR = 'E:\Codex\2026-11-28\f-codex\work\aurora-build'
$env:AURORA_BIND = '127.0.0.1:18765'
$env:AURORA_MAX_ROOMS = '32'
$env:RUST_LOG = 'aurora_relay=info,warn'
cargo run -p aurora-relay --offline
```

可另开终端检查：

```powershell
Invoke-RestMethod http://127.0.0.1:18765/health
```

### 3.2 启动被控端

```powershell
$env:CARGO_TARGET_DIR = 'E:\Codex\2026-11-28\f-codex\work\aurora-build'
$env:RUST_LOG = 'aurora_host=info,warn'
'<配对密码>' | cargo run -p aurora-host --offline -- `
  --relay ws://127.0.0.1:18765 `
  --password-stdin `
  --quality 72 `
  --max-width 1600 `
  --fps 20
```

host 参数：

```text
--relay --code --password --password-stdin --password-file --name --monitor --quality --max-width --fps --no-input --show-password
```

host 默认在本地 stdout 打印会话码和掩码密码。需要完整密码完成本机配对时，显式加 `--show-password`；完整值不得贴进公开 issue、聊天记录或验收截图。密码推荐用 `--password-stdin` 或 `--password-file`，避免 `--password` 出现在进程命令行。

### 3.3 运行 smoke 控制端

把 host 输出的会话码和密码放入当前终端的环境变量。下面是占位符，不要把真实秘密写进仓库：

```powershell
$env:CARGO_TARGET_DIR = 'E:\Codex\2026-11-28\f-codex\work\aurora-build'
$env:AURORA_CODE = '<host 输出的会话码>'
$env:AURORA_PASSWORD = '<完整密码；需要时用 --show-password 获取>'
cargo run -p aurora-client --bin aurora-smoke --offline -- `
  --relay ws://127.0.0.1:18765 `
  --output E:\Codex\2026-11-28\f-codex\outputs\aurora-smoke-frame.png `
  --timeout 30
```

`aurora-smoke` 参数：

```text
--relay --code --password --output --timeout
```

也支持环境变量 `AURORA_RELAY`、`AURORA_CODE`、`AURORA_PASSWORD`、`AURORA_SMOKE_OUTPUT`。它会：

1. 作为 Noise initiator 连接并完成握手。
2. 收到至少一帧真实 JPEG，解码为 RGBA 并保存 PNG。
3. 发送 `PointerMove`，检查 Windows 系统光标是否真实移动。
4. 发送 `ShiftLeft` 按下/抬起，检查系统按键状态。
5. 任一步失败时以非零状态退出。

验收输出应包含类似内容（数值可因桌面环境变化）：

```text
connected host=... os=windows monitors=1
monitor id=65537 x=0 y=0 width=3840 height=2160 scale=1.5
barrier latency=5 ms
frame size=1600x900
jpeg bytes=224263
input cursor_before=(1995, 1035) cursor_after_pointer=(409, 317) moved=true
key_injected=true key_released=true ctrl_c_down=true ctrl_c_released=true
```

### 3.4 已验证的回环记录

本次 Windows 实机结果：

```text
relay: 127.0.0.1:18765
host monitor: id=65537  x=0 y=0 width=3840 height=2160 scale=1.5
remote frame: 1600x900, JPEG 224263 bytes
barrier latency: 5 ms, 4 ms, 2 ms, 0 ms, 1 ms, 1 ms
mouse: (1995,1035) -> (409,317), moved=true
ShiftLeft: down=true, released=true
host log: pointer injected ... px=409 py=317
host log: mouse button injected button=Left action=Up
host log: key injected kind=down/up chars=0 (no key text)
```

证据文件：

```text
E:\Codex\2026-11-28\_coord\artifacts\aurora-desk\s1-final-6\evidence.txt
E:\Codex\2026-11-28\_coord\artifacts\aurora-desk\s1-final-6\aurora-remote-frame.png
E:\Codex\2026-11-28\_coord\artifacts\aurora-desk\s1-final-6\gui-connect.png
E:\Codex\2026-11-28\_coord\artifacts\aurora-desk\s1-final-6\gui-share.png
```

交付副本：

```text
E:\Codex\2026-11-28\f-codex\outputs\aurora-gui-connect.png
E:\Codex\2026-11-28\f-codex\outputs\aurora-gui-share.png
E:\Codex\2026-11-28\_coord\artifacts\aurora-desk\s1-final-6\aurora-remote-frame.png
```

源码快照内容哈希：

```text
2799cd62f9cc1fe48ef4293cb7f55d6595b39de848396cd8569e29c918b3bc66
```

## 4. 错误密码验收

错误密码必须让 Noise 握手失败，而不是只在 UI 上显示“密码错误”。协议层已有 `wrong_password_fails_the_handshake`。本次真实 relay 路径也验证了 controller 无法建立会话，host 记录握手超时/认证失败，且不会发送任何帧。

复现方式：保持 host 不变，在 smoke 新进程中把 `AURORA_PASSWORD` 换成另一个符合格式但错误的密码。预期 smoke 非零退出并报告认证失败；不得看到 `connected` 或 `frame size=`。

不要把真实密码写入脚本、命令行历史或截图。若必须自动输入，使用受限临时环境变量并在测试结束清除：

```powershell
Remove-Item Env:AURORA_PASSWORD
```

## 5. GUI 验收

启动：

```powershell
$env:CARGO_TARGET_DIR = 'E:\Codex\2026-11-28\f-codex\work\aurora-build'
cargo run -p aurora-client --offline
```

辅助环境变量：

```text
AURORA_START_PAGE=connect|share|settings
AURORA_MASK_SECRETS=1
```

`AURORA_MASK_SECRETS=1` 只用于截图遮罩显示；它不改变真实会话密码。截图后不要保留含真实密码的窗口或日志。

已验收：

- [x] GUI 窗口真实启动。
- [x] 顶部导航为「连接远程」「允许被控」「设置」。
- [x] 连接页可输入会话码和密码并显示连接状态。
- [x] 被控页显示会话码与密码；截图已遮罩密码。
- [x] 被控页「启动被控」已接 `HostSession`，可启动真实采集与共享。
- [x] 中文显示正常、暗色主题可读。
- [x] 连接页和被控页各有截图。
- [x] 真实远端帧由 `aurora-smoke` 保存 PNG 证明。

注意：现有 GUI 截图展示连接页和被控页，不包含“连接后的远程画面”截图；真实画面证据是 `aurora-remote-frame.png`，两者不能混为一张。

## 6. 安全与边界检查

### 6.1 已覆盖

- [x] 会话码错误格式被拒绝。
- [x] 密码低于 12 位、纯数字、低多样性被拒绝。
- [x] 错误密码在协议层握手失败，并在真实 relay 路径被拒绝。
- [x] relay payload 不包含密码字段，且只转发不透明密文。
- [x] relay 错误 JSON 无重复键。
- [x] 文件名 `..`、绝对路径、保留设备名、NUL、符号链接目标被路径净化测试拒绝。
- [x] 帧乱序、越界、超过 4 个 inflight 被拒绝或淘汰。
- [x] relay 有连接级令牌桶、2 MiB WebSocket 上限、768 KiB payload 上限、1 host + 1 controller 和房间清理。

### 6.2 未覆盖

- [ ] 按房间码/来源的失败尝试计数和锁定。
- [ ] 认证后的心跳超时与重连成功路径。
- [ ] 公网 `wss://` 证书校验运行测试；relay 自身无 TLS 终止。
- [ ] GUI 密码输入缓冲区的清零策略。
- [ ] 日志全量脱敏检查。
- [ ] 文件传输临时文件、哈希校验、原子改名（功能未实现）。
- [ ] 剪贴板默认关闭与用户确认（同步未实现）。

## 7. 日志与截图

建议日志：

```powershell
$env:RUST_LOG = 'aurora_relay=info,aurora_host=info,aurora_client=info'
cargo run -p aurora-relay --offline 2>&1 | Tee-Object -FilePath E:\Codex\2026-11-28\f-codex\work\relay.log
```

日志可以记录：

- 角色、协议版本、连接/断开时间。
- 脱敏会话码。
- 帧序号、尺寸、压缩后大小、错误类别。
- 注入事件的坐标与按键类别，但不记录用户输入文本。

日志不得记录：

- 密码、PSK、Noise 私钥、会话密钥。
- JPEG/RGBA 屏幕内容或剪贴板内容。
- 完整会话码（除非是受控的本机验收材料，并仍建议脱敏）。

截图前检查窗口、终端和任务栏，避免把 host stdout 中的密码或其它敏感信息带入画面。

## 8. 验收清单

### 构建与测试

- [x] `cargo check --workspace --offline` 通过。
- [x] `cargo test --workspace --offline` 全部通过（14 + 5 + 7 + 6）。
- [x] `cargo fmt --all -- --check` 通过。

### 核心闭环

- [x] relay + 真实 host 采集 + controller 本机回环。
- [x] 至少一帧真实 JPEG，尺寸与 `MonitorInfo` 缩放目标一致。
- [x] 鼠标真实移动。
- [x] `ShiftLeft` 真实按下/抬起。
- [x] 错误密码在真实路径被拒绝。
- [ ] 认证后的心跳超时与断线重连成功路径。

### GUI

- [x] GUI 真实启动。
- [x] 单应用三页与双模式入口。
- [x] 被控页接真实 `HostSession`。
- [x] 连接页/被控页截图，密码已遮罩。
- [x] 真实远端帧 PNG 证据。

### 跨平台与未实现项

- [ ] macOS 实机采集、授权与注入。
- [ ] Linux X11 实机采集与注入。
- [ ] Linux Wayland portal。
- [ ] 多显示器实机验收。
- [ ] 剪贴板、文件传输、音频、录屏、托盘、自启、权限管理。
- [ ] 安装包、签名、公证、自动更新。

本项目当前可以描述为“Windows 本机核心闭环已验证的开发版”；不能描述为“生产可用”或“完整支持 macOS/Linux”。
