# Aurora Desk V2 低延迟架构设计与 Java 工程化重构方案

> 本文档面向 Java 后端/工程背景的开发者，系统性剖析 Aurora Desk 当前卡顿与画面延迟高的根因，并给出重构后的整体架构、低延迟数据流以及 Rust 到 Java 工程模式的模块映射规范。

---

## 1. 现状诊断：5 大卡顿与高延迟根因

通过对仓库 `HEAD (22f8ed8)` 的源码审计，当前远程控制卡顿、画面延迟高和 P2P 难以直连主要由以下 5 个架构缺陷叠加导致：

| # | 模块与文件 | 问题现象 / 关键参数 | 对延迟与卡顿的影响 |
| --- | --- | --- | --- |
| 1 | `aurora-client/src/infrastructure/video/src/lib.rs` | FFmpeg 编码参数硬编码 `-g 1`（QSV 额外带 `-forced_idr 1 -idr_interval 0`），默认码率上限 `27_000_000` bps；`Encoder` 启动 `preroll = 4`，`Decoder` 启动 `preroll = 2` | **最大带宽与延迟杀手**：每帧都是全 I 帧（IDR），完全放弃 P 帧帧间压缩，单帧体积膨胀 10–30 倍；4K RGBA 经跨进程管道拷贝且同步停等，`preroll` 叠加天然带来 3–6 帧管线滞后 |
| 2 | `crates/aurora-server/src/main.rs` | `run_peer` 每转发一个 60 KiB 视频分片都要 3 次获取全局 `Mutex<RelayState>`（`target_peer`、`touch_room`、`peer_is_present`）；`OUTBOUND_QUEUE = 32`；视频与控制指令共用单条 TCP/WebSocket | **中继锁争用 + Bufferbloat**：高帧率并发下所有房间争抢同一把全局互斥锁；队列过深导致弱网下中继缓存大量过期画面帧，拖慢后续控制指令 |
| 3 | `aurora-common/src/p2p/src/lib.rs` & 配置 | `RendezvousClient::punch()` 只发 3 个包（共 120 ms）即结束发包并傻等 3 秒；`aurora-server` 默认 UDP 端口 `8765` 与 `aurora-p2p::DEFAULT_P2P_PORT` (`8766`) 不一致；Host/Client 默认 `p2p_server` 为空 | **P2P 几乎不可用**：两端 `rendezvous` 轮询间隔 350 ms，极易错过 120 ms 的打洞窗口；用户不手动填端口则根本不会触发 P2P，所有流量被迫走中继 |
| 4 | `aurora-client/src/app.rs` | H.264 整帧分支无条件执行 `self.remote.canvas.clone_from(&frame.rgba)`（4K 单帧约 33 MB） | **UI 线程抖动**：即使未启用本地 `web_ui_enabled`，渲染线程仍每帧执行一次 33 MB 内存分配与深拷贝 |
| 5 | 巨石文件结构 | `app.rs` (6332 行)、`aurora-host/src/lib.rs` (3510 行)、`aurora-server/src/main.rs` (2866 行)、`session.rs` (2732 行) | **可维护性差**：配置、领域模型、仓储、网络传输、业务编排、HTTP 控制器混在单文件中，难以定位性能瓶颈与独立演进 |

---

## 2. Java 工程模式映射指南

为了便于 Java 开发者快速理解与迭代，V2 按 Maven/Gradle 多模块 + Spring/Netty 分层理念组织 Rust Workspace：

| Java 工程概念 | Rust 对应概念 | Aurora Desk V2 落地方式 |
| --- | --- | --- |
| Multi-Module Parent POM | Cargo Workspace (`Cargo.toml`) | 根 `Cargo.toml` 统一管理依赖版本与子模块 |
| Maven Sub-module (`jar`) | Crate (`crates/*`) | 每个 crate 承担单一核心域（协议、视频、P2P、中继、被控端、控制端） |
| Java Package (`com.aurora.*`) | Rust Module (`mod` / 目录) | 按职责划分：`config`、`model`、`codec`、`rendezvous`、`punch`、`transport`、`repository`、`service`、`web` |
| Interface | `trait` | 如 `MessageWire` 等抽象传输契约 |
| Class / POJO / DTO | `struct` + `impl` | 如 `VideoEncoderConfig`、`EncodedPacket`、`RelayConfig`、`RoomStore`、`PunchEngine` |
| Facade / Starter 入口 | `lib.rs` / `main.rs` | `lib.rs` 保持精简，仅做模块声明与 `pub use` 门面导出 |

### 标准分层目录结构（V2 目标态）

```text
aurora-video/src/
├── lib.rs              # Facade 门面导出
├── config.rs           # VideoEncoderConfig（GOP、码率上限、preroll）
├── model.rs            # Gpu, GpuVendor, EncoderBackend, DecodeBackend, EncodedPacket
├── gpu.rs              # 跨平台 GPU 枚举实现
├── service/
│   ├── mod.rs
│   └── probe.rs        # FFmpeg 查找、编解码器探测、能力缓存
└── codec/
    ├── mod.rs
    ├── pipe.rs         # FFmpeg 子进程异步管道封装
    ├── encoder.rs      # P-Frame 长 GOP 硬件编码器 + 关键帧识别
    └── decoder.rs      # 低 preroll 硬件解码器

aurora-p2p/src/
├── lib.rs              # Facade 门面导出
├── config.rs           # ServerConfig, PunchConfig, 默认端口常量
├── model.rs            # Probe, Reply, ObservedPeer, P2pDataStats
├── probe.rs            # CLI 探测入口封装
├── rendezvous/
│   ├── mod.rs
│   ├── client.rs       # RendezvousClient（UDP 探测与兼容接口）
│   └── server.rs       # RendezvousServer（房间表、STUN Binding、限流）
├── punch/
│   ├── mod.rs
│   └── engine.rs       # PunchEngine（并发双向持续打洞 + Burst ACK）
└── transport/
    ├── mod.rs
    └── quic.rs         # P2pSession（Quinn QUIC + Noise_XXpsk3 数据通道）

aurora-server/src/
├── main.rs             # 启动入口（读取 Config -> 组装 Store/Service/Router）
├── config.rs           # RelayConfig（环境变量集中解析与校验）
├── model.rs            # Room, SharedRoom, PeerHandle, PeerOutbound, HTTP/Admin DTO
├── admin.rs            # 管理员认证与会话存储（保留）
├── repository/
│   ├── mod.rs
│   └── room_store.rs   # RoomStore（房间 CRUD、IP 限流、过期清理 janitor）
├── service/
│   ├── mod.rs
│   └── relay_service.rs# RelayService（路由转发、上下线通知、聚合状态）
├── transport/
│   ├── mod.rs
│   └── ws_handler.rs   # WebSocket 接入、本地缓存对端句柄、节流 touch_room
└── web/
    ├── mod.rs
    ├── admin_controller.rs  # 管理员 API 与 Cookie 处理
    └── static_controller.rs # 内嵌前端 HTML/CSS/JS/WASM/PWA 路由与安全头

aurora-host/src/
├── lib.rs              # HostSession 门面与会话编排
├── config.rs           # HostConfig, HostStatus, derive_p2p_endpoint
├── transport/
│   └── mod.rs          # HostWire, HostLink, DeliveryStats, spawn_host_writer
└── video.rs            # GpuEncoders（支持 force_keyframe）+ AdaptiveVideo
```

---

## 3. 重构后整体架构与双通道数据流

### 3.1 系统组件架构图

```mermaid
flowchart TB
    subgraph Client["控制端 (aurora-client)"]
        UI["GUI 渲染层 (app.rs)\n零冗余拷贝整帧/局部补丁"]
        CS["ControllerSession (session.rs)\n自动 P2P 推导 + 丢帧 resync"]
        CDEC["NativeDecoder\n低 preroll H.264 / zune-jpeg"]
    end

    subgraph Relay["中继与信令服务 (aurora-server)"]
        WS["ws_handler\n无锁缓存对端句柄 + 节流 touch"]
        RS["RelayService & RoomStore\n低水位队列 OUTBOUND_QUEUE=16"]
        WEB["web controllers\n/admin /app /api/status"]
        RDV["RendezvousServer (UDP)\n房间交换 + STUN Binding"]
    end

    subgraph Host["被控端 (aurora-host)"]
        HS["HostSession & HostLink\n控制/光标/视频三队列分离"]
        CAP["CaptureStage\nWGC 持续采集 + 64x64 脏矩形"]
        ENC["GpuEncoders (aurora-video)\nP-Frame GOP=120 + 按需 IDR"]
    end

    subgraph P2P["直连数据面 (aurora-p2p)"]
        PE["PunchEngine\n80ms 并发双向打洞 + Burst ACK"]
        QUIC["P2pSession\nQUIC 可靠流 + 内层 Noise_XXpsk3"]
    end

    UI <--> CS
    CS --> CDEC
    CS <-->|"WebSocket/TCP (控制 + 回退视频)"| WS
    WS <--> RS
    RS <-->|"WebSocket/TCP"| HS
    HS --> CAP --> ENC --> HS
    CS -.->|"UDP Probe"| RDV
    HS -.->|"UDP Probe"| RDV
    CS <--> PE <--> HS
    HS ==>|"QUIC over Punched UDP (直连画面)"| QUIC ==> CS
    WEB -.-> RS
```

### 3.2 双通道时序图（中继辅助 P2P 打洞 + 无缝回退）

```mermaid
sequenceDiagram
    participant H as Host (被控端)
    participant R as Relay WS (信令/中继)
    participant U as Relay UDP (Rendezvous)
    participant C as Client (控制端)

    H->>R: CreateShared(code, token)
    C->>R: Join(code)
    C<<->>H: Noise_XXpsk3 握手 + Hello/Welcome
    H->>C: 初始帧流经 Relay (含首个 IDR 关键帧)
    Note over H,C: 控制端/被控端自动推导同主机 UDP 端口并启动 P2P
    C->>R: P2pRequest(client_token) [Noise 密文]
    H->>R: P2pAccept(generation, host_token) [Noise 密文]
    par 并发探测与持续双向打洞
        H->>U: UDP Probe(code, Host, nonce)
        C->>U: UDP Probe(code, Controller, nonce)
        U-->>H: Reply(observed, peer=C_addr)
        U-->>C: Reply(observed, peer=H_addr)
        H->>C: PunchEngine 每 80ms 发送 AURORA-PUNCH1
        C->>H: PunchEngine 每 80ms 发送 AURORA-PUNCH1
        Note over H,C: 收到对端包后立即回发 3 个 Burst ACK (容忍同 IP 端口偏移)
    end
    H<<->>C: QUIC 握手 (复用同一已打洞 UDP socket) + 内层 Noise
    H->>R: P2pStatus(generation, active=true)
    H->>C: 视频帧切至 QUIC 直连 (键鼠控制仍走 Relay)
    C->>R: P2pAck(generation, seq)
    alt P2P 断开或 4s 无 ACK
        H->>R: P2pStatus(generation+1, active=false)
        H->>C: 立即切回 Relay + 强制产出 IDR 关键帧重同步
    end
```

---

## 4. 核心低延迟优化设计

### 4.1 视频低延迟管线（`aurora-video` + `aurora-host`）
1. **P-Frame 长 GOP 压缩**：
   - FFmpeg 编码参数由 `-g 1`（全 I 帧）调整为 `-g 120`（约 2 秒一个 GOP），保留 `-bf 0`、`+low_delay`、`-bsf:v dump_extra=freq=keyframe`。
   - 对 `h264_qsv` 移除强制每帧 IDR 的 `-forced_idr 1 -idr_interval 0`，释放硬件帧间预测压缩比，典型桌面场景码率下降 5–15 倍。
2. **默认码率上限收紧**：
   - `DEFAULT_MAX_BITRATE` 从 `27_000_000` bps 调整为 `12_000_000` bps（仍支持 `AURORA_H264_MAX_BITRATE` 覆盖），避免在常见公网上行带宽下触发持续拥塞与排队延迟。
3. **降低 Preroll 管线滞后**：
   - `Encoder` 初始 `preroll` 从 `4` 降至 `2`，`Decoder` 初始 `preroll` 从 `2` 降至 `1`，缩短首帧与稳态端到端缓冲深度。
4. **真实关键帧语义与按需 IDR**：
   - `Encoder::encode_packet()` 返回 `EncodedPacket { data, is_keyframe }`；首帧严格校验包含 SPS (7) + PPS (8) + IDR (5)，后续普通帧允许非 IDR VCL slice (1) 或 IDR (5)。
   - `HostMessage::FrameChunk.keyframe` 不再硬编码 `true`，而是如实填入 `frame.is_keyframe`。
   - 当控制端请求关键帧、分辨率变化、切屏、P2P 切回或编码恢复时，`GpuEncoders::encode(..., force_keyframe = true)` 重置槽位编码器以确保下一帧立即输出完整 IDR 帧。
5. **消除控制端 33 MB 无谓拷贝**：
   - `aurora-client/src/app.rs` 的 H.264 整帧分支仅在 `web_ui_enabled == true` 时保留副本，其余场景直接 `std::mem::take(&mut frame.rgba)` 零拷贝移交 `self.remote.canvas`。

### 4.2 高成功率并发打洞引擎（`aurora-p2p` + 自动端口推导）
1. **并发持续双向打洞 (`PunchEngine`)**：
   - 取代原先“发 3 个包（120 ms）然后干等 3 秒”的串行逻辑。
   - 拿到对端地址后，通过 `tokio::select!` 同时执行：
     - 定时器每 `80ms` 向 `peer` 发送 `AURORA-PUNCH1`；
     - 持续监听收包（2048 字节缓冲，避免 Windows `WSAEMSGSIZE`），忽略瞬时 ICMP `ConnectionReset`/`ConnectionRefused`；
     - 接受 **IP 与 `observed.peer.ip()` 一致且载荷匹配 `AURORA-PUNCH1`** 的源地址（兼容轻微端口漂移的 NAT 映射）；
     - 收到对端有效打洞包后立即回发 `3` 个 Burst ACK，确保对端也同步穿透成功。
2. **Quinn 低延迟传输配置**：
   - 保持 `keep_alive_interval = 1s`，`max_idle_timeout = 6s`，并显式调大单流接收窗口与连接接收窗口（如 `4 MiB` / `8 MiB`），避免高分辨率关键帧突发被默认流控窗口卡住。
3. **自动 P2P 地址推导**：
   - 在 `HostConfig` 和 `ControllerConfig` 中新增 `derive_p2p_endpoint(relay_url, configured)`：
     - 若显式配置了 `p2p_server`，优先使用显式地址；
     - 若未配置且未设置 `AURORA_AUTO_P2P=0`，当 `relay_url` 的主机是 IP 字面量（或可解析的 `host:port`）时，自动推导同主机同端口（对应 `aurora-server` 默认监听的同端口 UDP 8765）；
     - 推导失败或 UDP 打洞不可达时自动静默回退至中继链路，不破坏现有单测与纯中继部署。

### 4.3 高并发低延迟中继转发（`aurora-server`）
1. **热路径无锁缓存对端句柄**：
   - 在 `ws_handler::run_peer` 中维护连接本地变量 `cached_target: Option<PeerHandle>`。转发视频分片时优先直接向 `cached_target.tx.send(...)` 投递；仅在首次或发送失败（对端重连/离开）时回源 `RoomStore::target_peer` 刷新缓存，把“每分片 3 次全局锁”降为稳态“0 次查表锁”。
2. **活跃时间节流更新**：
   - 在 `run_peer` 中记录 `last_touch: Instant`，仅当 `last_touch.elapsed() >= Duration::from_secs(2)` 时才调用 `RoomStore::touch_room`，避免每秒数百个视频分片反复争抢全局锁。
3. **低水位有界背压**：
   - 将 `OUTBOUND_QUEUE` 从 `32` 缩减为 `16`（约 1 MiB 级别缓存上限），既能容纳单帧多分片突发，又大幅降低慢连接场景下的过期帧排队延迟。

---

## 5. 兼容性与安全边界

- **协议版本保持不变**：继续使用 `PROTOCOL_VERSION = 7`，不破坏 `aurora-proto` 线上字段布局与 `aurora-web-core` 浏览器 WASM 客户端。
- **P2P 加密语义不变**：仍保持 QUIC + 内层 `Noise_XXpsk3` 双向认证，静态自签 TLS 证书不是信任锚。
- **安全桌面保护不变**：Winlogon 锁屏画面仍强制走 `0x00` 密封通道且不进入 P2P 队列。
- **演进建议**：后续可进一步将 `aurora-client/src/app.rs` 与 `session.rs` 按 Java MVC 模式拆分，并考虑引入原生编码库（如 MediaCodec/NVENC SDK/VideoToolbox）彻底消除 FFmpeg 子进程跨管道 RGBA 拷贝开销。
