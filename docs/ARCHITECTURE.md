# Aurora Desk 架构设计

本文描述当前 `0.1.0` 的 crate 职责、任务模型和数据流。标注“已实现”的部分能在 Windows 本机真实运行；标注“未实现”的部分不能按设计文字推断为可用功能。

## 1. Workspace 组成

| crate | 类型 | 职责 | 当前状态 |
| --- | --- | --- | --- |
| `aurora-proto` | library | 消息枚举、Noise、Argon2id、分片、代际去重、路径净化、常量 | 已实现，22 个测试 |
| `aurora-file` | library | 文件接收/发送状态机：安全文件名、临时文件、长度与 SHA-256 校验、原子改名、共享目录扫描、单遍摘要与磁盘配额 | 已实现，11 个测试；relay 回环双向文件 smoke 通过 |
| `aurora-relay` | binary | WebSocket 房间、密文转发、按房间/按来源 IP 限流、背压、房间清理；管理员登录、受保护在线成员快照、浏览器远控入口；可选内嵌 UDP rendezvous | 已实现，24 个测试，含真实 WebSocket、管理员 Cookie/限流/登录态、在线成员与 Secure Cookie、`/health` P2P 字段、同源 HTML/CSS/JS/WASM/PWA 资源与公开状态泄漏检查 |
| `aurora-p2p` | library + binary | UDP rendezvous、基础 STUN Binding、打洞探测、QUIC + Noise P2P 数据通道、`aurora-p2p-server` / `aurora-p2p-probe` | 已实现，19 个测试；同机真实 1600×900 P2P 数据流已验收，跨公网 NAT 未验收 |
| `aurora-p2p` | library + binary | UDP rendezvous、基础 STUN Binding、打洞探测、QUIC + Noise P2P 数据通道、`aurora-p2p-probe` | 已实现，19 个测试；同机真实 1600×900 P2P 数据流已验收，跨公网 NAT 未验收 |
| `aurora-clipboard` | library | 独立阻塞线程上的文本剪贴板桥接 | 已实现，1 个测试；待双机实机验收 |
| `aurora-host` | library + binary | xcap 采集、SIMD 下载（`fast_image_resize`）、瓦片脏矩形检测、局部帧 JPEG 编码、输入注入、HostSession、P2P 帧发送与 relay 回退、CLI | 已实现，30 个测试（lib 25 + main 5）；Windows 真实回环验证 |
| `aurora-client` | library + GUI + smoke | controller session、整帧/局部帧接收、画布合成与局部纹理上传、zune-jpeg 快速解码、P2P 回退、egui 三页 GUI、`aurora-smoke`；Android APK 控制端 | 已实现，38 个测试；GUI 与真实 P2P 帧验证 |
| `aurora-web-core` | library（wasm32） | 复用 `aurora-proto` 的 Noise/Argon2id/bincode/FrameGate/FrameAssembler（含 FrameRect 局部帧），导出裸 C ABI 供 `/app` 的 JS 调用 | 已实现，3 个测试；原生测试与 WASM 固定向量一致，Edge/Firefox 真实客户端均收到 JPEG 帧 |

依赖方向：

```mermaid
flowchart LR
    P["aurora-proto"]
    F["aurora-file"]
    P2["aurora-p2p"]
    B["aurora-clipboard"]
    P2 --> P
    R["aurora-relay"] --> P2
    H["aurora-host"] --> P
    H --> F
    H --> P2
    H --> B
    C["aurora-client"] --> P
    C --> F
    C --> P2
    C --> H
    C --> B
    W["aurora-web-core (WASM)"] --> P
    R -.->|"include_bytes! assets"| W
```

`aurora-client` 依赖 `aurora-host`，是为了在同一个 GUI 的「允许被控」页内启动 `HostSession`，而不是要求用户开两个 GUI。relay 不依赖 host/client，也不解析 Noise 内容。

## 2. 线程与任务模型

### 2.1 relay

- 每个 WebSocket 连接一个 Tokio 任务。
- 房间表由 `Arc<Mutex<RelayState>>` 共享。
- 每个房间保存 host/controller 的 channel sender、创建时间、最后活动时间。
- 每个连接有令牌桶；payload 只做大小检查、房间查找和通道转发。
- 按来源 IP 维护建房/加入尝试滑动窗口与活跃房间计数；可信代理后可选用 `X-Real-IP`/`X-Forwarded-For` 识别来源。
- 后台 janitor 每 30 秒清理过期房间。

采集、解码等阻塞工作不进入 relay。

### 2.2 host

- `HostSession::start_on` 在调用方 runtime 上启动 host 任务，GUI 可直接复用。
- 网络任务负责 relay JSON、Noise、控制消息和帧分片发送。
- 采集与编码两级流水线（独立阻塞线程）：Windows 采集线程保持一个 WGC 视频录制会话，并用独立泵线程持续消费 xcap 的无缓冲帧通道、只保留最新帧；其他平台或 WGC 不可用时回退单次抓屏。采集线程做静屏快检、投递分辨率缩放与 64×64 瓦片脏矩形检测，编码线程只裁切/编码变化矩形或整帧。两级之间用单槽队列；JPEG 帧共享客户端差分基线，因此全部保持端到端帧许可；当前每帧 IDR 的 H.264 整帧可被 latest 队列替换，避免慢链路把“采样→编码→网络写”串成 stop-and-wait。JPEG 帧被丢弃时不推进差分基线，下一次成功帧仍覆盖期间的全部变化。
- 键鼠注入成功后通过 `watch` nudge 立即唤醒采集（25 ms 节流），交互延迟不再受帧间隔上限约束；`RequestKeyframe` 与 P2P 路径切换则强制整帧重同步。
- 质量/显示器设置通过 `watch` channel 下发到采集线程。
- 输入注入串行处理；测试验证使用真实 Windows 输入状态，而不是仅记录事件。
- 等待 controller 时每 30 秒发送 relay 保活 ping；连接失败后最多重试 5 次，退避上限 30 秒。
- 文本剪贴板启用时，`aurora-clipboard` 在独立阻塞线程持有 `arboard::Clipboard`，网络任务只通过 channel 收发文本。

采集与输入分离是关键：抓屏/JPEG 编码不能阻塞控制消息处理，否则鼠标事件会被帧编码延迟拖慢。

### 2.3 client

- GUI 线程运行 `eframe/egui`。
- 网络、Noise、帧重组与 JPEG 解码在 Tokio runtime 中运行。
- 桌面 GUI 保留远端整幅 RGBA 画布：局部帧只解码补丁、blit 进画布并用 `TextureHandle::set_partial` 上传补丁区域；全帧才整体重建纹理。
- controller 通过有界 channel 接收命令、发送事件。
- 输入在 GUI 画面区域捕获，转换为归一化坐标和 `ControlMessage`。
- `aurora-smoke` 复用 `ControllerSession`，但用命令行参数连接并验证真实帧/输入，不启动 GUI。

### 2.4 P2P rendezvous 与数据面

- `aurora-relay` 内置 P2P rendezvous 服务（默认 `0.0.0.0:8766`），按会话码维护 host/controller 的最新公网 endpoint 与 nonce。可通过 `AURORA_P2P_ENABLED=0` 关闭、`AURORA_P2P_BIND` 覆盖绑定地址。
- 每个探测包是固定 29 字节二进制帧；服务端只回复 JSON 的 `observed`/`peer` 地址，不转发任何屏幕、密码或 Noise 数据。
- 同一 UDP 端口兼容 RFC 5389 基础 STUN Binding，返回 `XOR-MAPPED-ADDRESS`；无认证、无 TURN。
- 房间默认 120 秒无探测后过期；有总房间上限和按来源 IP 的探测令牌桶，畸形/超长包直接丢弃。
- 客户端从同一个 UDP socket 发送探测并接收 peer 地址，然后向对方连续发送打洞包。打洞成功只代表 UDP 五元组可达。
- relay 设置 `AURORA_P2P_BIND` 时会在同一进程启动该服务；`/health` 增加 `p2p.enabled/rooms/max_rooms/probes/rejected/rate_limited`。未设置时行为与原 relay 一致。
- 打洞成功后，`aurora-p2p::data` 把同一个已打洞 UDP socket 直接交给 Quinn（不重新绑定端口），建立一条 QUIC 双向流；屏幕帧分片经 QUIC 可靠有序流发送。QUIC 负责重传、拥塞控制、路径 MTU 发现和 keep-alive，应用层不再手写 UDP 重传协议。
- 每一条 P2P 应用消息仍在 QUIC 之上再套一层 Noise transport：使用 `Noise_XXpsk3` 以相同密码/会话码完成双向认证，握手 prologue 为 `aurora-p2p-data/v1/` + `session_id`。`session_id` 由会话码、client token、host token 经 SHA-256 派生，两个 token 只通过 relay 的 Noise 会话交换，因此旧会话、旁路 UDP 注入或错误 session id 都不能通过 P2P Noise 握手。
- P2P 只承载 host→controller 的 `FrameChunk`/`FrameRect` 与 `P2pHeartbeat`；控制消息（键鼠、画质、剪贴板等）始终走 relay 的可靠有序 Noise 通道。relay 控制面不会因为 P2P 建立而关闭。
- QUIC 使用仓库内置的静态自签 TLS 证书（`crates/aurora-p2p/certs/`，私钥会随 `include_bytes!` 编译进库）。该证书**不是信任锚**，客户端明确跳过证书链/主机名校验；真正的身份认证、消息机密性和完整性来自内层 Noise。不要把 P2P 描述为“证书校验通过”或“PKI 认证”。
- `accept_host` 只接受来源地址与 rendezvous peer 一致的 QUIC 连接；来源不匹配的连接会被忽略并继续等待，避免先到的扫描连接造成拒绝服务。

**P2P 数据面状态机（host 侧）**

1. 收到 controller 经 relay Noise 发来的 `P2pRequest { client_token }`，生成随机 `host_token`，派生 `session_id`，回 `P2pAccept { generation, host_token }`。
2. 启动 `accept_host`：UDP rendezvous → punch → QUIC accept → Noise responder。
3. Noise 就绪后标记 `active`，发送 `P2pStatus { generation, active: true }`；采集帧按当前 generation 写入 P2P 队列。
4. 每 2 秒发送 `P2pHeartbeat`；只有收到同 generation 的 `P2pAck` 才刷新 `last_ack`。
5. P2P 建连、打洞、QUIC、Noise、数据发送任一步失败，或 4 秒无 ACK，立即把当前 generation +1，发送 `P2pStatus { active: false, reason }`，后续帧全部回到 relay。

**P2P 数据面状态机（client 侧）**

1. 连接认证后若配置了 P2P 服务，发送 `P2pRequest` 并启动 6 秒协商 watchdog；收到 `P2pAccept` 后派生相同 `session_id`，启动 `connect_controller`。
2. P2P Noise 就绪（或收到同 generation 的 `P2pStatus active`）后标记 active；P2P 帧进入与 relay 共用的 `FrameGate`，再交给 `FrameAssembler`。
3. 每收到 P2P 帧或心跳就通过 relay 发 `P2pAck { generation, seq }`。
4. P2P 建连/握手/数据失败，或 5 秒无有效 P2P 数据，立即回退 relay；relay 控制面保持连接。
5. `FrameGate` 以 `(generation, seq, offset)` 去重：旧 generation、重复分片、乱序分片全部丢弃，relay 与 P2P 双路径不会重复注入同一帧。

### 2.5 Web 控制台与浏览器客户端

- `aurora-relay` 通过 `include_str!`/`include_bytes!` 内嵌 `admin.html`、`admin.js`、`app.html`、`app.css`、`app.js` 和 `aurora_core.wasm`，同源提供 `/`、`/admin`、`/app`、`/assets/*`、公共 `/api/status` 与受保护 `/api/admin/*`；不依赖外部 CDN、npm 运行时或外部服务，离线可运行。
- `/admin` 先校验管理员登录态；登录成功后每 3 秒轮询 `/api/admin/overview`，展示服务概览、在线 host/controller、完整会话码、来源 IP、连接时长与可接管状态。管理员 Cookie 为随机 32 字节令牌，服务端只保存 SHA-256 摘要，30 分钟滑动过期；所有动态文本通过 `textContent` 写入。
- 管理员页面的远控表单把 host 会话码与密码一次性交接给同标签页 `/app`；配对密码不进入 URL 或 relay，浏览器仍在 WASM 内完成 Argon2id/Noise。`can_control` 仅在 host 存在且 controller 为空时为真。
- 浏览器客户端 `/app` 是独立 controller：`app.js` 加载同源 WASM，WASM 内复用 `aurora-proto` 的 snow Noise、Argon2id PSK、bincode 与 `FrameAssembler`。密码只进入 WASM 的 Argon2id 调用，随后输入框清空；relay 的 `join/payload` JSON 中看不到密码或 PSK，只有 Noise 密文。
- WASM 通过两个 JS import 与宿主交互：`aurora_random_fill`（`crypto.getRandomValues`）和 `aurora_now_ms`（`Date.now`）。不能在 WASM 内调用 `std::time::SystemTime::now()`，否则 wasm32-unknown-unknown 上会 trap；帧重组的时间戳由 JS 时钟提供。
- 浏览器一期只实现 relay 数据面；不请求 P2P，不实现剪贴板、文件传输与显示器选择，默认使用 `monitors[0]`。同一房间可混用浏览器和桌面客户端，1 个席位可控制，其余席位只读观看。
- `aurora_core.wasm` 可由 `scripts/build-web-core.ps1` 离线重建；脚本使用 `wasm32-unknown-unknown` target，构建后复制到 `crates/aurora-relay/assets/`。修改 `aurora-proto`/`aurora-web-core` 后必须重建 WASM 再构建 relay。
- Web 信任边界：页面与 WASM 由 relay 同源提供，被攻陷的 relay 可以篡改 JS/WASM 或返回恶意页面。浏览器内 Noise 能防止 relay 解密数据，但不能防止 relay 主动投毒前端代码；正式部署应使用受控静态资源与 TLS 反向代理。

## 3. 数据流

```mermaid
sequenceDiagram
    participant H as Host
    participant R as Relay
    participant P as P2P Rendezvous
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
    H->>C: FrameChunk / FrameRect (0..n) over relay
    C->>H: P2pRequest (relay Noise)
    H->>P: rendezvous / punch
    C->>P: rendezvous / punch
    H<<->>C: QUIC over punched UDP + inner Noise
    H->>C: FrameChunk / FrameRect (generation>0) over P2P
    C->>H: P2pAck (relay Noise)
    C->>H: PointerMove / Key / MouseButton (relay Noise)
```

顺序：

1. relay `create` / `join`。
2. Noise 三步握手。
3. controller 发 `Hello`；host 校验版本后回 `Welcome`。
4. controller 发质量与关键帧请求。
5. host 先通过 relay 开始帧流；若双方都配置了 P2P 服务，controller 在 relay Noise 内发 `P2pRequest`。
6. 打洞、QUIC 和内层 Noise 均成功后，host 后续帧改走 P2P；控制消息继续走 relay。
7. 任一步失败或数据超时，host/client 自动回退 relay，并用 generation 递增 + `FrameGate` 防止双路径重复帧。
8. 任一方结束或断开后清理两条通道。

## 4. 屏幕采集与编码

已实现：

- `xcap` 枚举显示器并抓取 RGBA。
- 优先主显示器；`monitor_id` 切换采集目标。
- 固定原画传输：`max_width = 3840`（≤4K 不缩放），JPEG 质量固定 92。
- `2026-12-04` 本轮验证显示器 `3840×2160`、`scale_factor=1.5`；常规回环输出 `1280×720`，P2P smoke 输出 `1600×900`。
- 采集在线程中运行，使用有界 channel；队列满时阻塞采集线程形成背压，避免无限内存增长。
- `2026-12-07` 起输出为变化区域差分：64×64 瓦片外接矩形经 `FrameRect` 更新（面积 >65% 退化整帧，每 300 个局部帧全帧重同步），静止画面零视频流量；同轮回环实测光标活动期间补丁多为 `128×128`~`512×384`。

未实现：

- 多屏实机验收（只有 1 台显示器）。

## 5. 帧分片与重组

- host 为每帧分配递增 `seq`。
- JPEG 按 `MAX_FRAME_CHUNK = 60 KiB` 切片；整帧每片是一条 `HostMessage::FrameChunk`，局部更新每片是一条 `HostMessage::FrameRect`（携带画布尺寸与补丁矩形）。
- 每片带 `generation`：`0` 表示纯 relay；P2P 激活或每次回退后递增。relay 与 P2P 共用同一序号空间。
- relay 路径上，每片经 relay Noise 加密后作为一条 `payload`；P2P 路径上，每片先 bincode 编码，再经 P2P Noise transport 加密，然后写入 QUIC 双向流。
- controller 使用 `FrameAssembler` 重组；拒绝乱序、越界，最多保留 4 个 inflight 帧。
- controller 在重组前先经过 `FrameGate`：丢弃重复 `seq`、旧 `generation`、非连续 `offset` 的分片；同一帧若从 relay 和 P2P 各到达一次，只有先到且通过 gate 的副本会进入组装器。
- 同一 `seq` 的分片元数据必须一致；不一致返回协议错误。
- controller 每 2 秒驱动 `sweep`，清理超过 2 秒仍未完成的帧。
- 单帧总长上限 8 MiB。

## 6. 画质与设置

controller 可发送：

- JPEG 质量固定 92（原画）；
- 最大宽度固定 3840（按显示器原生分辨率传输，不做缩放）；
- 目标帧率 30–120；
- 可选 `monitor_id`。

host 会钳制参数并通知采集线程：用户偏好固定为原画质量与原始分辨率，目标帧率钳制到
30–120。该偏好是手动挡的上限；整帧写包或编码耗时超出帧预算时，host 会在内部逐级降低分辨率、JPEG 质量与帧率（最低 15 fps），避免 4K JPEG 编码把实际帧率拖到个位数。分辨率降档不会影响全屏抓取成本，因此编码判断与采集判断分离；切换分辨率后的首帧不参与慢帧判定，连续编码出现明确余量后再逐级回升到原画。重连后 controller 重新发送初始设置与关键帧请求。

客户端与浏览器 UI 均不再提供清晰度、画质、分辨率选项：「设置 → 显示与性能」
只显示固定档位“原画 · 原始分辨率”与 30–120 fps 的帧率滑块，会话底栏显示静态
“清晰度 · 原画”标签。固定原画意味着 ≤4K 显示器全程跳过发送端缩放，减少被控端
CPU 开销。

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
- Windows 普通权限下，host 在程序启动阶段通过 UAC 预启动隐藏的提权输入
  助手（`--input-helper-*` 回环握手后经 127.0.0.1 转发事件），用于控制
  任务管理器等管理员窗口。运行期间不会再次请求 UAC；
  `--no-elevate-input`/设置项可关闭。
- 同一次启动 UAC 还会安装 `aurora-secure-service.exe`（Program Files，
  LocalSystem 自动启动）。服务通过固定命名管道 broker 校验当前控制台会话、
  协议版本和随机 token，再用系统令牌在 `winsta0\Winlogon` 启动短生命周期
  助手；助手用 GDI `BitBlt` 采集锁屏、用 `SendInput` 注入键鼠。输入桥只在
  真实锁屏（`session_is_locked()==Some(true)`）且主控制端开启远程键鼠时建立。
- 锁屏助手帧不会进入普通桌面的明文视频优化：host 为每个安全帧分片强制使用
  Noise transport 密文（协商明文画面时标记为 `0x00`），且不写入 P2P 视频
  队列，避免 relay 或旁路观察到密码输入画面。
- UAC 安全桌面不启动输入桥：检测到非锁屏的 Winlogon 桌面时只上报
  `SecureDesktop { active: true, interactive: false }`，避免自动点击 UAC。
- 残余风险：broker 管道 ACL 允许 Interactive Users，安装 token 对当前用户
  可读，因此同一用户权限的恶意进程仍可能请求锁屏助手；当前未实现
  Authenticode 签名/调用方哈希校验，文档不得宣称已完全隔离同用户攻击。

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
- controller 每 8 秒发送应用层 ping；30 秒未收到任何被控端消息即判定心跳超时并进入重连。
- host 同样在 30 秒未收到控制消息时终止会话并重试。

已实测：先收到首帧，再杀掉并重启 relay；controller 自动重连（第 1 次因 relay 退出失败，第 2 次因 host 尚未重新建房返回 `RoomMissing`），host 重新创建房间后完成 Noise 握手并收到新会话帧（seq 重新从 1 开始）。

未完成：

- 未显式发送 relay `leave`；当前依赖 socket 关闭触发席位释放。
- GUI 退出、远端断开和重连过程中的旧帧/旧输入队列清理还需完整验收。
- 跨公网、NAT 切换与弱网重连未测试。

## 10. 剪贴板与文件传输

文本剪贴板已实现：

- `aurora-clipboard` 用独立阻塞线程持有 `arboard::Clipboard`，避免跨 await 使用平台剪贴板对象。
- 双向同步 UTF-8 文本，默认开启（可在「共享选项」中关闭），单条上限 12 KiB。
- 通过 `ClipboardText` 控制/主机消息传输；内容不写日志。
- 待双机实机验收；同机回环共享系统剪贴板，不能证明跨机同步。

文件传输已实现（桌面客户端、双向）：

- 协议消息：`FileOffer` / `FileAccept` / `FileChunk` / `FileComplete` / `FileCancel` / `FileDigest`，全部在 Noise 会话内，仅走 relay 控制通道；浏览器不支持。
- `aurora-file` 提供共享状态机：`IncomingTransfer` 先写同目录 `.aurora-part-*` 临时文件，校验长度与 SHA-256 后 flush 并原子改名；`OutgoingFile` 以 60 KiB 有界分片读取，并在这同一遍读取中增量计算摘要。`FileOffer.sha256` 全零表示摘要稍后由 `FileDigest` 消息送达。
- 单遍流式设计去掉了会话建立时对共享目录的预哈希，也去掉了 controller 选择大文件上传前的同步哈希；4 GiB 文件不会在发 offer 阶段阻塞画面或输入。
- 接收端 `ReceivePolicy` 在 `IncomingTransfer::begin` 前检查目标卷剩余空间并保留 512 MiB；host 另有 `file_receive_quota_bytes`（CLI `--receive-quota-gb`，默认 16 GiB）限制接收目录内普通文件总量，包括进行中的 `.aurora-part-*` 临时文件。
- host 的 `file_receive_dir` 接收 controller 上传；`file_share_dir` 只做快速元数据枚举，把顶层普通文件（跳过符号链接和目录，最多 16 个）以不含预哈希的 `FileOffer` 公布给 controller 下载，接收后才按 60 KiB 分片读取并计算摘要。协议没有任意路径浏览/读取接口。
- controller 的上传 `transfer_id` 使用高半区（从 `0x8000_0000`），host 下载 offer 从 1 开始，避免两个方向混淆。
- 限制：单文件 4 GiB，单块 60 KiB，单条控制消息 62 KiB；同一会话同一时刻最多一个上传和一个下载；接收配额为目录总量近似值（并发外部写入可能造成短暂超出）；没有断点续传/并发多文件；跨公网大文件与弱网未验收。
- 安全边界：文件名净化、保留名拒绝、符号链接拒绝、重名候选与原子落盘都在接收端执行；文件内容不写日志。

剪贴板图片与文件剪贴板仍未实现。

## 11. 界面形态

### 11.1 桌面 GUI

单应用三页：

- 「连接远程」：会话码、密码、连接状态；连接后显示远程画面、显示器切换、画质/帧率与延迟。
- 「允许被控」：本机会话码/密码、启动/停止 `HostSession`、键鼠授权开关、启动时自动开启被控（默认开启）、平台提示。
- 「设置」：relay 地址、设备名、画质、最大宽度、帧率、自动重连、剪贴板文本同步（默认开启）、文件传输开关与接收/共享目录（默认开启）。

已真实启动并截图：

```text
E:\Codex\2026-11-28\f-codex\outputs\aurora-gui-connect.png
E:\Codex\2026-11-28\f-codex\outputs\aurora-gui-share.png
```

截图使用 `AURORA_MASK_SECRETS=1` 遮罩密码。被控页的「启动被控」已接真实 `HostSession`；不是旧版的占位按钮。

### 11.2 服务端控制台与浏览器客户端

- `/`、`/admin`：管理员登录与在线客户端控制台，3 秒轮询受保护快照；已在 Chromium/In-app Browser 真实验证登录、host/controller、完整会话码、接管按钮与从 `/admin` 进入 `/app` 的完整远控链路。
- `/app`：同源浏览器 controller；已在 Edge 与 Firefox 161.0.1 上收到真实 `1600×900` JPEG 帧，Edge 额外验证鼠标移动、左键 down/up、Shift down/up 与 35 秒静置心跳。
- 两个独立 Edge 实例同时打开控制台、两个 host + 桌面/浏览器两个 controller 并行会话已实测，`/api/status` 记录 `rooms=2, hosts=2, controllers=2`。
- 更新 host 和 relay 后，每个房间可容纳 1 个控制端与最多 3 个观看端。各连接独立加密、排队和调节画质。

## 12. 性能与边界

- 默认原画（质量 92、最大宽度 3840）、60 fps。
- `2026-12-04` 本轮真实 P2P smoke：显示器 `3840×2160`、`scale_factor=1.5`，输出 `1600×900` 帧，JPEG `174303` 字节（超过 2 个 60 KiB 分片，至少 3 片）。
- 同一 smoke 的 P2P 统计：host `p2p_udp_datagrams_sent=784` / `received=84`，client `udp_sent=94` / `udp_received=909`，`p2p_frames>0`；`frame via_p2p=true`，证明真实屏幕帧走了 UDP P2P 而不是仅 relay。
- 输入屏障延迟 `3/1/5/25/2/1 ms`，这是本机回环下的处理确认，不是公网端到端延迟。
- WebSocket/TCP 队头阻塞在 MVP 中接受。
- 单帧上限 8 MiB；帧队列有界。
- P2P 的 QUIC 重传/拥塞控制与路径 MTU 发现由 Quinn 处理；跨公网真实 NAT、弱网、丢包与网络切换仍未验收，不能把本机回环数据当成公网性能结论。

## 13. 当前架构缺口

1. relay 无内置 TLS 终止，公网依赖反向代理；部署路径见 `DEPLOYMENT.md`。
2. P2P 屏幕数据面已在本机回环真实跑通（QUIC + Noise + relay 自动回退），但跨公网真实 NAT/弱网未验收；没有 TURN，对称 NAT 可能无法直连，此时只能回退 relay。
3. 多显示器只完成单屏实机验证。
4. 剪贴板图片、音频、录屏、托盘、自启、权限管理未实现；文件传输仅桌面客户端，浏览器不支持。
5. macOS/Linux 未实机验证。
6. 跨公网/弱网/NAT 重连未测试。
7. 浏览器客户端未接入 P2P，只支持 relay 数据面；浏览器也不支持剪贴板、文件传输和显示器选择。
8. Safari 未实机验收；当前只实测 Chromium（Chrome/Edge）与 Firefox。
9. 浏览器页面与 WASM 由 relay 同源提供；relay 被攻陷时可篡改前端资源，这是 Web 部署的信任边界。
