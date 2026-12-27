# Aurora Desk 路线图

路线图按“真实闭环优先”标注，不把未接通的 UI、协议常量或路径函数计入完成。当前 `0.1.0` 已在 Windows 本机完成 P0 主路径，但仍有明确的可靠性与安全缺口。

## 状态标记

- `[x]` 已实现，并有自动测试或本次可复现实机验证。
- `[~]` 已实现一部分，但缺少跨平台、异常路径或实机验收。
- `[ ]` 未实现。

## P0：核心闭环

目标：relay + 真实采集 + 主控 GUI 查看 + 键鼠注入 + 会话码/密码 + 断线重连。

### 协议与密码学

- [x] 固定协议版本 `5` 与消息枚举（版本 1→2：P2P 控制消息与 `FrameChunk.generation`；版本 2→3：双向 `FileDigest` 与待定摘要 offer；版本 4→5：`ClipboardImage` 重定义为分片 PNG 并向 responder 暴露 `AuthFailed` 错误，bincode 不兼容，已强制升版）。
- [x] 会话码生成、规范化与字符集校验。
- [x] 密码最低 12 字符、16 位自动生成、拒绝纯数字与低多样性密码。
- [x] Argon2id PSK 派生与 `Zeroizing<[u8; 32]>`。
- [x] `Noise_XXpsk3` 握手、密文往返、错误密码失败。
- [x] `FrameChunk` 8 MiB 上限、60 KiB 分片、4 个 inflight 与重组。
- [x] `FrameChunk.generation` 数据面代际、`FrameGate` 重复/旧代际/乱序分片丢弃。
- [x] `P2pRequest` / `P2pAccept` / `P2pReject` / `P2pStatus` / `P2pHeartbeat` / `P2pAck` 控制消息。
- [x] `derive_p2p_session_id(code, client_token, host_token)` 与 Noise prologue 绑定。
- [x] P2P 握手 prologue 不匹配测试（错误 session id 不能完成 Noise）。
- [x] 文件名净化、路径穿越拒绝、保留设备名、符号链接目标拒绝。
- [x] relay 错误 JSON 无重复键，`Protocol(String)` 可往返。
- [x] `FrameAssembler` 校验同一 `seq` 的元数据一致性。
- [x] client 驱动 2 秒重组超时 `sweep`。

### Relay

- [x] `aurora-server` 入口、`AURORA_BIND`、`AURORA_MAX_ROOMS`。
- [x] `/`、`/health`、WebSocket `/ws`。
- [x] `create` / `join` / `payload` / `leave` / `ping`。
- [x] 1 host + 1 controller、重复创建冲突、满房拒绝。
- [x] 仅 controller 加入时通知 host。
- [x] 密文 payload 转发。
- [x] 房间 12 小时寿命、无 controller 时 10 分钟空闲清理。
- [x] 每连接按字节令牌桶（16 MiB/s，突发 24 MiB）；后按需移除——中继不再限制码流速率。
- [x] 256 KiB WebSocket JSON 消息上限、65,535 字节二进制 payload 密文上限。
- [x] 24 个测试，包含真实 WebSocket 房间生命周期、双向转发、`/health` P2P 状态、同源 HTML/CSS/JS/WASM/PWA 资源、`/api/status` 无秘密字段、管理员登录/限流/受保护成员快照与 12 路并发状态请求。
- [x] 按房间统计的加入尝试限流（60 秒 10 次）；relay 看不到 Noise 握手结果，尚不是密码失败专用计数。
- [x] 按来源 IP 的加入尝试限流（60 秒 60 次）、活跃房间上限（8）与建房尝试配额（10 分钟 20 次）。
- [x] 可选 `AURORA_TRUST_PROXY`：仅在可信反向代理后启用，按 `X-Real-IP`/`X-Forwarded-For` 最右值识别客户端。
- [ ] relay 自身 TLS 终止；当前必须依赖反向代理。
- [x] 同源管理员 Web 控制台：`/admin` 登录、在线 host/controller 与完整会话码、选择会话后输入被控端密码进入 `/app`、3 秒轮询、无 CDN、窄屏可用。
- [x] Chromium/Edge 与 Firefox 真实浏览器控制台验收；两个独立浏览器实例可同时打开。

### P2P / NAT 打洞

- [x] 新增 `aurora-p2p` crate：固定 29 字节 UDP 探测帧、JSON peer 回复、nonce 校验。
- [x] UDP rendezvous 服务端：按会话码维护 host/controller endpoint，房间 120 秒过期、房间上限、按来源 IP 探测限流、畸形包丢弃。
- [x] 打洞客户端与 `aurora-p2p-probe` CLI，同 socket 收发 punch 包，兼容 Windows `WSAECONNRESET`/`WSAEMSGSIZE`。
- [x] `aurora-p2p-server` 独立进程；`aurora-server` 可通过 `AURORA_P2P_BIND` 同进程启动，`/health` 返回 `p2p` 状态。
- [x] P2P rendezvous 服务已内置在 `aurora-server` 中（默认启用，`AURORA_P2P_BIND` 覆盖地址，`AURORA_P2P_ENABLED=0` 关闭），`/health` 返回 `p2p` 状态。
- [x] 19 个自动测试；Windows 本机连续 3 轮双进程 `punch_ok`，并新增 QUIC + Noise 打洞后往返、错误 session id 拒绝、60 KiB 多 UDP datagram 分片测试。
- [x] 基础 STUN Binding（RFC 5389）兼容：同一 UDP 端口返回 XOR-MAPPED-ADDRESS，无认证。
- [ ] TURN/中继回退。
- [x] 将屏幕数据面接入 P2P：打洞后的同一 UDP socket 交给 Quinn，QUIC 双向流承载 `FrameChunk`，每消息再经 Noise transport 加密并绑定 `session_id`。
- [x] P2P 直连优先、失败自动回退 relay：P2P 建连/打洞/QUIC/Noise/数据任一步失败或 5 秒无有效数据（host 侧 4 秒无 ACK）自动回退；控制面始终走 relay。
- [x] relay 与 P2P 双路径去重：generation 递增 + `FrameGate` 按 `(generation, seq, offset)` 丢弃重复/旧/乱序分片。
- [x] 本机真实 smoke：1600×900、JPEG 174303 字节、多分片、`frame via_p2p=true`、UDP 计数 94/909；不是仅证明 relay 可用。
- [~] 跨公网真实 NAT、弱网、网络切换和 TURN 未验收；对称 NAT 可能无法直连，只能回退 relay。
- [ ] 浏览器客户端 P2P：当前 `/app` 只走 relay 数据面，桌面客户端才接入 UDP P2P。

### Host

- [x] `aurora-host` CLI：`--relay --code --password --password-stdin --password-file --name --monitor --fps --no-input --clipboard --record --p2p --show-password --list-gpus`（画质固定原画，`--fps` 30–120）。
- [x] 会话码生成与本地 stdout 掩码密码；完整密码仅 `--show-password` 显式输出，且不进入 tracing 日志。
- [x] Noise responder 与 `Hello` / `Welcome`。
- [x] `xcap` 真实显示器枚举、主屏选择。
- [x] JPEG 缩放编码与 `FrameChunk` 分片。
- [x] 采集移到独立阻塞线程 + 有界 channel，避免阻塞输入处理。
- [x] `enigo` 真实鼠标移动、按键、滚轮和文本注入路径。
- [x] 30 秒 relay 保活 ping（等待控制端阶段）。
- [x] 连接失败后最多 5 次、退避上限 30 秒的重试。
- [x] Windows 本机真实帧、鼠标和 `ShiftLeft` 注入验证。
- [~] 多显示器选择：`monitor_id` 会切换目标，只有单屏实机验证。
- [ ] 显示器热插拔、分辨率变化和负坐标多屏实机验收。
- [x] 认证后的链路健康超时判定（30 秒无控制消息终止会话）。
- [x] 可选 `--p2p IP:PORT`：P2P 帧发送队列、2 秒心跳、4 秒 ACK 超时、回退后 generation 递增。

### Client / GUI

- [x] 单应用三页：`连接远程`、`允许被控`、`设置`。
- [x] 连接页真实连接、Noise initiator、`Hello` / `Welcome`。
- [x] JPEG 解码、纹理更新、画面缩放。
- [x] 鼠标、滚轮、键盘事件发送。
- [x] 显示器切换与画质/帧率设置。
- [x] 连接状态、延迟与帧率显示。
- [x] `允许被控`页接 `HostSession`，可启动真实采集与共享。
- [x] GUI 真实启动、中文显示、暗色主题。
- [x] 连接页与被控页截图，密码遮罩。
- [x] `aurora-smoke` 真实帧保存与输入验证，失败非零退出。
- [x] `aurora-smoke --p2p` / `--require-p2p`：记录 `p2p_active/generation/p2p_frames/relay_frames/udp_datagrams`，要求至少一帧真实 P2P 数据。
- [x] 自动重连：连接失败后的指数退避、重新握手与认证后心跳超时已实现；relay 重启后的完整重连已在 Windows 本机实测。
- [ ] 连接后的远程画面 GUI 截图（当前真实帧证据为独立 PNG）。
- [x] GUI 密码输入缓冲区在断开和退出时清零；`HostSession` 密码副本使用 `Zeroizing<String>`。

### 服务端界面与浏览器客户端

- [x] `aurora-server` 同源托管 `/`、`/admin`、`/app`、`/assets/*` 与 `/api/status`，所有资源内嵌、离线可运行、无外部 CDN。
- [x] 服务端控制台只读、3 秒自动刷新，展示服务/版本/协议/运行时长/房间/host/controller/P2P 统计/最近活动；不显示密码、PSK、密钥或完整会话码。
- [x] `aurora-web-core` WASM crate：复用 `aurora-proto` 的 snow Noise、Argon2id、bincode、`FrameGate`、`FrameAssembler`，导出裸 C ABI 给 `/app`。
- [x] 浏览器 `/app` controller：真实 JPEG 显示、鼠标移动/点击/滚轮、键盘 down/up、8 秒 Ping/30 秒心跳。
- [x] Rust 固定向量与 WASM 自检交叉验证：同一握手哈希 `f63f7294...e1dc92`，Rust 与 WASM 的 msg1/msg2/msg3 长度一致。
- [x] Edge/Chromium 与 Firefox 161.0.1 的 `/app` 均收到真实 `1600×900` JPEG；Edge 额外验证真实键鼠注入与 35 秒静置不断线。
- [x] 两个独立浏览器实例同时打开控制台；两个 host + 桌面/浏览器两个 controller 并行成功（`rooms=2 hosts=2 controllers=2`）。
- [~] Safari 未实机验收；当前只承诺 Chromium 与 Firefox 实测结果。
- [ ] 浏览器客户端 P2P（当前只支持 relay 数据面）。
- [ ] 浏览器剪贴板、文件传输、显示器选择。
- [ ] 同一 host 多 controller 并行（当前明确限制为 1）。

### 真实回环

- [x] Windows 本机 relay + 真实 host 采集 + controller。
- [x] 至少收到一帧真实 JPEG，尺寸为 `1280×720`。
- [x] 鼠标真实移动 `(1340,948) -> (410,316)`。
- [x] 可打印组合键 `Ctrl+C` 真实按下/抬起。
- [x] `ShiftLeft` 真实按下/抬起。
- [x] 错误密码在真实 relay 路径拒绝。
- [x] 保存不含明文密码的回环证据与 GUI 截图。
- [x] relay 中断后的完整重连成功路径验收（`aurora-smoke --reconnect` + relay 进程重启）。
- [x] 独立 `aurora-p2p-server` + relay + host + client 三进程 1600×900 P2P 数据面 smoke：`frame via_p2p=true`，UDP datagram 计数增长。
- [x] relay（内置 P2P）+ host + client 三进程 1600×900 P2P 数据面 smoke：`frame via_p2p=true`，UDP datagram 计数增长。
- [x] relay + host + `aurora-smoke` 双向文件传输：800033 字节上传 + 500035 字节下载，SHA-256 一致，无临时文件残留。

## P1：可用性与质量

- [~] 剪贴板文本同步：双向 UTF-8、默认开启、12 KiB 上限、独立阻塞线程；单测通过，待双机实机验收。
- [x] 剪贴板图片同步：双向 PNG、默认开启、解码上限 4096×4096、编码后 4 MiB、60 KiB 分片控制消息、独立阻塞线程收发；桌面端实现（浏览器仅 relay 数据面，仍不支持）。
- [x] 文件传输（桌面端）：offer/accept/chunk/complete/cancel，上传与共享目录下载双向。
- [x] 文件临时写入、SHA-256 校验、原子改名；单文件 4 GiB、60 KiB 分片、单上传/单下载并发限制。
- [x] 文件传输单遍流式化：`OutgoingFile` 读取分片时增量计算摘要，`FileDigest` 在 `FileComplete` 前补发；会话建立和选择上传文件时不再预哈希，大文件不阻塞首帧/输入。
- [x] 接收端磁盘保护：默认保留 512 MiB 空间；host 接收目录默认 16 GiB 配额（`--receive-quota-gb`，0 表示不限），配额包含进行中的临时文件。
- [~] 文件传输跨公网大文件、弱网、断点续传与多文件并发未验收；浏览器不支持。
- [ ] 多显示器实机验证与坐标回归测试。
- [ ] 基于队列/带宽的画质、分辨率、帧率自适应。
- [ ] 变化区域或 tile 更新。
- [x] 连接质量与带宽统计（GUI 显示延迟、帧率、JPEG 大小与估算 Mbps）。
- [~] 认证后心跳超时、relay 重启重连已测试；网络切换与跨公网/弱网重连未测试。
- [ ] GUI 远程画面截图纳入固定验收流程。

## P2：产品化

- [ ] 用户账号、设备目录、设备在线状态与连接同意/审批后台。
- [ ] 音频传输。
- [x] 录屏（host 本地会话录制）：`--record <DIR>` 输出 MJPEG 帧 + `frames.jsonl` 索引 + `recording.json` 摘要；整帧与局部帧在保留画布上合成，独立工作线程不阻塞会话（H.264 会话跳过）。
- [x] 托盘图标与菜单：显示/隐藏窗口、开始/停止共享、重新生成会话码、彻底退出；`设置 → 系统托盘` 可关闭（默认开启）。
- [x] 开机自启：`设置 → 开机自启` 注册登录后以 `--hidden` 后台启动（Windows 注册表 / macOS LaunchAgent / Linux XDG autostart），保存设置时同步。
- [x] 密码失败在线锁定：host 按房间统计 PSK 解密失败（10 分钟滑动窗口），5/10/20 次分别锁定 1/5/30 分钟，锁定期间新握手直接拒绝；超时不计数，`AURORA_HOST_LOCKOUT=off` 可关闭。
- [ ] 权限管理与连接同意。
- [ ] 安装包与卸载流程。
- [ ] 代码签名、macOS 公证。
- [ ] 自动更新与签名校验。
- [ ] macOS 实机验证（启动时自动请求屏幕录制/辅助功能授权已实现）。
- [ ] Linux X11 实机验证。
- [ ] Linux Wayland portal 适配与实机验证。
- [ ] 依赖审计、SBOM 与漏洞报告渠道。

## 验收命令

```powershell
cd F:\codex工作区\aurora-desk
$env:CARGO_TARGET_DIR = 'E:\Codex\2026-11-28\f-codex\work\aurora-build'
cargo fmt --all -- --check
cargo check --workspace --offline
cargo test --workspace --offline
cargo build --workspace --release --offline
```

真实回环与截图步骤见 [TESTING.md](TESTING.md)。

## 完成定义

核心闭环已经能在 Windows 本机真实运行，但发布前至少还需：

1. 按 `DEPLOYMENT.md` 做一次真实 `wss://` 反向代理验收。
2. 对 macOS/Linux 做目标平台实机验收，否则继续标注“未验证”。
3. 补跨越 NAT/弱网/网络切换的重连与心跳验收。
