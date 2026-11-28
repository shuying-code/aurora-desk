# Aurora Desk 路线图

路线图按“真实闭环优先”标注，不把未接通的 UI、协议常量或路径函数计入完成。当前 `0.1.0` 已在 Windows 本机完成 P0 主路径，但仍有明确的可靠性与安全缺口。

## 状态标记

- `[x]` 已实现，并有自动测试或本次可复现实机验证。
- `[~]` 已实现一部分，但缺少跨平台、异常路径或实机验收。
- `[ ]` 未实现。

## P0：核心闭环

目标：relay + 真实采集 + 主控 GUI 查看 + 键鼠注入 + 会话码/密码 + 断线重连。

### 协议与密码学

- [x] 固定协议版本 `1` 与消息枚举。
- [x] 会话码生成、规范化与字符集校验。
- [x] 密码最低 12 字符、16 位自动生成、拒绝纯数字与低多样性密码。
- [x] Argon2id PSK 派生与 `Zeroizing<[u8; 32]>`。
- [x] `Noise_XXpsk3` 握手、密文往返、错误密码失败。
- [x] `FrameChunk` 8 MiB 上限、60 KiB 分片、4 个 inflight 与重组。
- [x] 文件名净化、路径穿越拒绝、保留设备名、符号链接目标拒绝。
- [x] relay 错误 JSON 无重复键，`Protocol(String)` 可往返。
- [ ] `FrameAssembler` 校验同一 `seq` 的元数据一致性。
- [ ] client 驱动 2 秒重组超时 `sweep`。

### Relay

- [x] `aurora-relay` 入口、`AURORA_BIND`、`AURORA_MAX_ROOMS`。
- [x] `/`、`/health`、WebSocket `/ws`。
- [x] `create` / `join` / `payload` / `leave` / `ping`。
- [x] 1 host + 1 controller、重复创建冲突、满房拒绝。
- [x] 仅 controller 加入时通知 host。
- [x] 密文 payload 转发。
- [x] 房间 12 小时寿命、无 controller 时 10 分钟空闲清理。
- [x] 每连接按字节令牌桶（16 MiB/s，突发 24 MiB）。
- [x] 2 MiB WebSocket 消息上限、768 KiB payload 上限。
- [x] 5 个测试，包含真实 WebSocket 房间生命周期与双向转发。
- [ ] 按房间码/来源统计的密码失败计数与锁定。
- [ ] 单 IP 创建房间配额。
- [ ] relay 自身 TLS 终止；当前必须依赖反向代理。

### Host

- [x] `aurora-host` CLI：`--relay --code --password --password-stdin --password-file --name --monitor --quality --max-width --fps --no-input --show-password`。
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
- [ ] 认证后的链路健康超时判定。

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
- [~] 自动重连：连接失败后的指数退避与重新握手已实现；认证后心跳超时未完成。
- [ ] 连接后的远程画面 GUI 截图（当前真实帧证据为独立 PNG）。
- [ ] GUI 密码输入缓冲区清零策略。

### 真实回环

- [x] Windows 本机 relay + 真实 host 采集 + controller。
- [x] 至少收到一帧真实 JPEG，尺寸为 `1600×900`。
- [x] 鼠标真实移动 `(1995,1035) -> (409,317)`。
- [x] 可打印组合键 `Ctrl+C` 真实按下/抬起。
- [x] `ShiftLeft` 真实按下/抬起。
- [x] 错误密码在真实 relay 路径拒绝。
- [x] 保存不含明文密码的回环证据与 GUI 截图。
- [ ] relay 中断后的完整重连成功路径验收。

## P1：可用性与质量

- [ ] 剪贴板文本同步，默认关闭。
- [ ] 剪贴板图片同步，限制尺寸与内存。
- [ ] 文件传输：offer/accept/chunk/complete/cancel。
- [ ] 文件临时写入、SHA-256 校验、原子改名、并发和空间限制。
- [ ] 多显示器实机验证与坐标回归测试。
- [ ] 基于队列/带宽的画质、分辨率、帧率自适应。
- [ ] 变化区域或 tile 更新。
- [ ] 连接质量与带宽统计。
- [ ] 认证后心跳超时、网络切换与完整重连状态机测试。
- [ ] GUI 远程画面截图纳入固定验收流程。

## P2：产品化

- [ ] 音频传输。
- [ ] 录屏。
- [ ] 托盘图标与菜单。
- [ ] 开机自启。
- [ ] 权限管理与连接同意。
- [ ] 安装包与卸载流程。
- [ ] 代码签名、macOS 公证。
- [ ] 自动更新与签名校验。
- [ ] macOS 屏幕录制/辅助功能授权引导与实机验证。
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

1. 补齐认证后心跳超时和完整重连验收。
2. 消除剪贴板默认值与未实现状态的不一致。
3. 增加按房间/来源的密码失败限制，或明确要求高熵密码并限制公网暴露。
4. 明确 relay TLS 部署路径。
5. 对 macOS/Linux 做目标平台实机验收，否则继续标注“未验证”。
