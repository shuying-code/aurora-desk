# Aurora Desk 架构设计

本文描述当前 `0.1.0` 的 crate 职责、任务模型和数据流。标注“已实现”的部分能在 Windows 本机真实运行；标注“未实现”的部分不能按设计文字推断为可用功能。

## 1. Workspace 组成

| crate | 类型 | 职责 | 当前状态 |
| --- | --- | --- | --- |
| `aurora-proto` | library | 消息枚举、Noise、Argon2id、分片、路径净化、常量 | 已实现，14 个测试 |
| `aurora-relay` | binary | WebSocket 房间、密文转发、按字节限流、背压、房间清理 | 已实现，6 个测试，含真实 WebSocket |
| `aurora-host` | library + binary | xcap 采集、JPEG、输入注入、HostSession、CLI | 已实现，7 个测试；Windows 真实回环验证 |
| `aurora-client` | library + GUI + smoke | controller session、egui 三页 GUI、`aurora-smoke` | 已实现，6 个测试；GUI 与真实帧验证 |

依赖方向：

```mermaid
flowchart LR
    P["aurora-proto"]
    R["aurora-relay"] --> P
    H["aurora-host"] --> P
    C["aurora-client"] --> P
    C --> H
```

`aurora-client` 依赖 `aurora-host`，是为了在同一个 GUI 的「允许被控」页内启动 `HostSession`，而不是要求用户开两个 GUI。relay 不依赖 host/client，也不解析 Noise 内容。

## 2. 线程与任务模型

### 2.1 relay

- 每个 WebSocket 连接一个 Tokio 任务。
- 房间表由 `Arc<Mutex<RelayState>>` 共享。
- 每个房间保存 host/controller 的 channel sender、创建时间、最后活动时间。
- 每个连接有令牌桶；payload 只做大小检查、房间查找和通道转发。
- 后台 janitor 每 30 秒清理过期房间。

采集、解码等阻塞工作不进入 relay。

### 2.2 host

- `HostSession::start_on` 在调用方 runtime 上启动 host 任务，GUI 可直接复用。
- 网络任务负责 relay JSON、Noise、控制消息和帧分片发送。
- 采集在独立阻塞线程中运行，通过容量为 2 的有界 `mpsc` channel 把 JPEG 事件交给网络任务。
- 质量/显示器设置通过 `watch` channel 下发到采集线程。
- 输入注入串行处理；测试验证使用真实 Windows 输入状态，而不是仅记录事件。
- 等待 controller 时每 30 秒发送 relay 保活 ping；连接失败后最多重试 5 次，退避上限 30 秒。

采集与输入分离是关键：抓屏/JPEG 编码不能阻塞控制消息处理，否则鼠标事件会被帧编码延迟拖慢。

### 2.3 client

- GUI 线程运行 `eframe/egui`。
- 网络、Noise、帧重组与 JPEG 解码在 Tokio runtime 中运行。
- controller 通过有界 channel 接收命令、发送事件。
- 输入在 GUI 画面区域捕获，转换为归一化坐标和 `ControlMessage`。
- `aurora-smoke` 复用 `ControllerSession`，但用命令行参数连接并验证真实帧/输入，不启动 GUI。

## 3. 数据流

```mermaid
sequenceDiagram
    participant H as Host
    participant R as Relay
    participant C as Controller
    H->>R: create(code)
    R-->>H: created
    C->>R: join(code)
    R-->>C: joined
    R-->>H: peer_joined
    C->>H: Noise msg1
    H->>C: Noise msg2
    C->>H: Noise msg3
    C->>H: Hello
    H->>C: Welcome
    C->>H: SetQuality + RequestKeyframe
    H->>C: FrameChunk(0..n)
    C->>H: PointerMove / Key / MouseButton
```

顺序：

1. relay `create` / `join`。
2. Noise 三步握手。
3. controller 发 `Hello`；host 校验版本后回 `Welcome`。
4. controller 发质量与关键帧请求。
5. host 开始帧流；controller 重组、解码、显示。
6. 任一方结束或断开后清理会话。

## 4. 屏幕采集与编码

已实现：

- `xcap` 枚举显示器并抓取 RGBA。
- 优先主显示器；`monitor_id` 切换采集目标。
- 按 `max_width` 等比例缩放，JPEG 默认质量 72。
- 本次验证显示器 `3840×2160`、`scale_factor=1.5`，输出 `1600×900` 帧。
- 采集在线程中运行，使用有界 channel；队列满时阻塞采集线程形成背压，避免无限内存增长。

未实现：

- 自适应码率/分辨率/帧率；当前只有手动 `SetQuality`。
- tile 或变化区域差分；当前每帧整帧 JPEG。
- 多屏实机验收（只有 1 台显示器）。

## 5. 帧分片与重组

- host 为每帧分配递增 `seq`。
- JPEG 按 `MAX_FRAME_CHUNK = 60 KiB` 切片，每片是一条 `HostMessage::FrameChunk`。
- 每片经 Noise 加密后作为一条 relay `payload`。
- controller 使用 `FrameAssembler` 重组；拒绝乱序、越界，最多保留 4 个 inflight 帧。
- 单帧总长上限 8 MiB。

已知缺口：

- `FrameAssembler` 尚未校验同一 `seq` 各分片的 `monitor_id`、尺寸、时间戳和 `keyframe` 一致性。
- `sweep(now_ms, max_age_ms)` 已实现并有单测，但 controller 连接循环尚未每 2 秒驱动它。
- 完成重组后，controller 解码 JPEG；尺寸/像素数与声明不一致时会作为网络错误处理。

## 6. 画质与设置

controller 可发送：

- JPEG 质量 20–92；
- 最大宽度 480–3840；
- 目标帧率 1–30；
- 可选 `monitor_id`。

host 会钳制参数并通知采集线程。设置是“手动生效”，不是基于延迟、队列深度或丢帧的自动控制回路。重连后 controller 重新发送初始设置与关键帧请求。

## 7. 多显示器与坐标

`MonitorInfo` 包含 `id`、逻辑桌面位置 `x/y`、物理像素 `width/height`、`scale_factor`。

已实现：

- host 枚举所有显示器并发送给 controller。
- controller 可按 `monitor_id` 切换目标。
- host 在 `PointerMove` 中按 `monitor_id` 查找目标显示器。
- 输入坐标语义为“采集帧内归一化 0..1”。
- Windows 下 `enigo` 使用逻辑桌面坐标，host 按 `scale_factor` 换算：

```text
logical_x = monitor.x / scale_factor
logical_y = monitor.y / scale_factor
logical_w = monitor.width / scale_factor
logical_h = monitor.height / scale_factor
```

不要把这套坐标描述为物理像素。单测覆盖了负偏移和 `scale_factor=1.5`；但只有 1 台显示器实机验证，多屏排列、负坐标多屏和热插拔仍未验收。

## 8. 输入注入

- `enigo` 负责鼠标、按键、滚轮和文本。
- 鼠标按钮与键盘事件路径已在 Windows 真实注入。
- 按键名通过受控映射表转换，不接受任意系统扫描码。
- `--no-input`/`allow_input=false` 会跳过注入。
- 注入错误只记录类别与坐标，不记录用户文本内容。

真实回环验证：

```text
鼠标 (1995,1035) -> (409,317)
ShiftLeft down=true, released=true
host: pointer px=409 py=317; mouse button; key kind/chars only
```

## 9. 重连与会话生命周期

已实现：

- controller 连接失败/中断后指数退避，重新 join 并重新 Noise 握手，上限 20 秒。
- host 连接失败后最多重试 5 次，退避上限 30 秒。
- 重连不复用旧 `TransportState`。

未完成：

- controller 每 8 秒发送应用层 ping；尚未根据 pong/帧间隔实现认证后的 30 秒超时判定。
- 未显式发送 relay `leave`；当前依赖 socket 关闭触发席位释放。
- GUI 退出、远端断开和重连过程中的旧帧/旧输入队列清理还需完整验收。

## 10. 剪贴板与文件传输

两者均未实现。

协议层已有：

- `ClipboardText` / `ClipboardImage` 消息；
- `FileOffer` / `FileAccept` / `FileChunk` / `FileComplete` / `FileCancel`；
- 文件名净化、保留名拒绝、符号链接目标拒绝、重名候选。

但这不等于功能可用：没有实际文件读写、临时文件、SHA-256 校验、原子改名、并发限制，也没有剪贴板读写与用户确认。GUI 的剪贴板开关标注“尚未实现”。

## 11. GUI 形态

单应用三页：

- 「连接远程」：会话码、密码、连接状态；连接后显示远程画面、显示器切换、画质/帧率与延迟。
- 「允许被控」：本机会话码/密码、启动/停止 `HostSession`、键鼠授权开关、平台提示。
- 「设置」：relay 地址、设备名、画质、最大宽度、帧率、自动重连。

已真实启动并截图：

```text
E:\Codex\2026-11-28\f-codex\outputs\aurora-gui-connect.png
E:\Codex\2026-11-28\f-codex\outputs\aurora-gui-share.png
```

截图使用 `AURORA_MASK_SECRETS=1` 遮罩密码。被控页的「启动被控」已接真实 `HostSession`；不是旧版的占位按钮。

## 12. 性能与边界

- 默认质量 72、最大宽度 1600、20 fps；本次 smoke 使用 1600 宽、20 fps。
- 本次真实帧 `1600×900`、JPEG `224263` 字节。
- 输入屏障延迟 `5/4/2/0/1/1 ms`，这是本机回环下的处理确认，不是公网端到端延迟。
- WebSocket/TCP 队头阻塞在 MVP 中接受。
- 单帧上限 8 MiB；帧队列有界。
- 公网性能、丢包、弱网和长时间稳定性未测试。

## 13. 当前架构缺口

1. 认证后的心跳超时与完整重连状态机未完成。
2. 帧重组元数据一致性校验和 2 秒超时驱动未完成。
3. 没有按房间/来源的密码失败限制。
4. relay 无内置 TLS 终止，公网依赖反向代理。
5. 多显示器只完成单屏实机验证。
6. 剪贴板、文件传输、音频、录屏、托盘、自启、权限管理未实现。
7. macOS/Linux 未实机验证。
