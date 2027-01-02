<a id="readme-top"></a>

<div align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/banner-dark.svg" />
    <source media="(prefers-color-scheme: light)" srcset="assets/banner-light.svg" />
    <img alt="Aurora Desk" src="assets/banner-dark.svg" width="100%" />
  </picture>
</div>
# Aurora Desk

<p align="center">🌐 <b>语言 / Language</b>：<a href="README.md">简体中文</a> · <a href="README.en.md">English</a> · <a href="README.zh-TW.md">繁體中文</a> · <a href="README.ja.md">日本語</a> · <a href="README.ko.md">한국어</a> · <a href="README.ru.md">Русский</a> · <a href="README.es.md">Español</a> · <a href="README.fr.md">Français</a> · <a href="README.de.md">Deutsch</a> · <a href="README.pt-BR.md">Português</a></p>

Aurora Desk 是一个用 **Rust** 编写的端到端加密远程桌面项目，目标形态是单个桌面应用同时提供「连接远程」「允许被控」「设置」「帮助」四个入口。`0.1.0` 已在 Windows 本机跑通一条真实核心闭环：中继配对、被控端屏幕采集、JPEG 帧传输、主控端显示、键鼠回注和错误密码拒绝均有对应实现或可复现验证。服务端由单二进制 `aurora-server`（WebSocket 中继 + 同源 Web 控制台 + 内嵌 WASM 浏览器客户端 + 内置 P2P rendezvous/STUN，默认启用，无需独立进程）组成；屏幕数据面支持 P2P 直连优先，失败自动回退中继。

<p>
  <a href="https://github.com/shuying-code/aurora-desk/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/shuying-code/aurora-desk/actions/workflows/ci.yml/badge.svg"></a>
  <img alt="Release Build" src="https://github.com/shuying-code/aurora-desk/actions/workflows/release.yml/badge.svg">
  <img alt="Rust" src="https://img.shields.io/badge/rust-1.89%2B-orange">
  <img alt="Platform" src="https://img.shields.io/badge/platform-Windows%20%7C%20macOS%20%7C%20Linux%20%7C%20Android%20%7C%20Web%20PWA-2f6fed">
  <img alt="License" src="https://img.shields.io/badge/license-Non--Commercial%20(planned)%20%7C%20Cargo%3A%20MIT-yellow">
  <img alt="Release" src="https://img.shields.io/github/v/release/shuying-code/aurora-desk?display_name=tag">
</p>

> [!WARNING]
> 这不是生产版，也不是“完整支持 Windows/macOS/Linux”。当前真实实机验证只在 Windows 完成；macOS 和 Linux 只保留了跨平台代码路径，尚未验收。

> [!NOTE]
> **架构重构说明**：仓库已拆分为 **11-member 并行 Cargo Workspace**（共享核心 `crates/` + 服务端 `aurora-server/` + 桌面端 `aurora-client/` + 浏览器 WASM 子模块 `aurora-server/web-core/` + Android 控制端 `crates/aurora-android/`），并完成全部 Rust 源码中文注释与统一发布工作流 `.github/workflows/release.yml`。详见 [docs/ARCHITECTURE_V2.md](docs/ARCHITECTURE_V2.md) 与各模块说明（[aurora-server/README.md](aurora-server/README.md)、[aurora-client/README.md](aurora-client/README.md)）。

---

## 为什么选择 Aurora Desk

- **真·端到端加密（零信任中继）**：控制端与被控端通过 `Noise_XXpsk3_25519_ChaChaPoly_BLAKE2s` 握手，PSK 由独立密码与会话码经 Argon2id 派生；`aurora-server` 仅转发密文，不持有密码、PSK 或密钥。
- **单进程服务端 + 浏览器直连**：`aurora-server` 一个二进制同时提供 WebSocket 中继、UDP P2P 会合信令、`/admin` 管理员控制台与 `/app` 内嵌 WASM 浏览器控制端，无需数据库、外部 CDN 或多进程编排。
- **P2P 直连优先 + 自动回退中继**：UDP 打洞后经 QUIC + Noise 传输屏幕帧，失败或 5 秒无数据自动回退 WebSocket relay；同源浏览器端与桌面端均可接入。
- **11-Crate 并行 Workspace**：协议层、P2P 传输层、视频管线、控制端核心、被控端核心、纯 UI 库、桌面入口、Android 动态库、服务端与 WASM 核心边界清晰，并行编译更高效，且 `aurora-proto` 零 `tokio`/`quinn` 依赖、天然兼容 WASM。
- **原生体验 + 低延迟局部更新**：Windows WGC 持续抓屏 + 64×64 瓦片脏矩形局部更新 + 向日葵式单帧在途背压管线，静止画面零视频流量；内置本地浏览器工作台与系统托盘。

---

## 功能

### 现在能做到什么

- 单应用四页：`连接远程`、`允许被控`、`设置`、`帮助`；`允许被控`页已接 `HostSession`，可直接启动真实采集与共享；`帮助`页内嵌用户操作手册与服务端部署文档，离线可用。
- 「星雾玻璃」界面已落地：深空星雾背景、半透明玻璃卡片、线性图标、雷达状态与远端会话 HUD；设置页可切换 `星雾 / 云母 / 纯色` 三档材质，Windows 11 的「云母」档通过 DWM Mica 生效。
- 被控端使用 `xcap` 采集真实显示器；Windows 10/11 使用持续运行的 Windows Graphics Capture（WGC）会话，避免每帧重建抓屏会话，持续录制失败时回退单次抓屏。画面缩放后编码为 JPEG，经 `FrameChunk` 分片发送；64×64 瓦片变化检测只把变化瓦片的外接矩形编码成 `FrameRect` 局部更新，静止画面零视频流量。
- 向日葵式交互管线：键鼠注入成功后立即触发采集（8 ms 节流），主控端与浏览器客户端把局部补丁合成进保留画布、只上传补丁区域。视频帧从采集到写完整帧只允许一帧在途，慢链路会反向节流采集而不是丢弃补丁；每 300 个局部帧或 P2P 路径切换/关键帧请求时整帧重同步。
- 中继使用 WebSocket `/ws`，只转发 Noise 密文；有房间配对、1 host + 最多 4 客户端（1 主席位可控制 + 3 观看席位，需 host 与 relay 均为最新版本）、房间寿命/空闲清理、消息大小上限和连接级限流。
- UDP rendezvous 服务：按会话码交换双方公网 UDP endpoint，支持 UDP 打洞探测、房间 120 秒过期、按来源 IP 探测限流和房间数上限；同一 UDP 端口兼容标准 STUN Binding（XOR-MAPPED-ADDRESS），只交换地址，不接触屏幕内容或密钥。
- P2P 屏幕数据面：打洞成功后把同一 UDP socket 交给 Quinn，屏幕帧经 QUIC 可靠有序流传输；每条应用消息仍在 QUIC 之上经 Noise transport 加密并绑定 `session_id`。P2P 失败或 5 秒无数据自动回退 relay，`FrameGate` 按 generation/seq/offset 去重。
- 管理员 Web 控制台：relay 同源提供 `/admin` 登录入口和受保护的 `/api/admin/*` 接口；登录后可查看在线 host/controller、完整会话码、来源 IP 与连接时长，选择等待中的 host 后输入被控端密码，直接在当前浏览器标签页通过 `/app` 建立端到端加密远控。管理员会话使用 30 分钟滑动的 HttpOnly Cookie；未登录接口只返回 401。
- 浏览器客户端：relay 同源提供 `/app`，浏览器内通过 WASM 复用 `aurora-proto` 的 `Noise_XXpsk3`、Argon2id 与 bincode，作为 controller 显示真实 JPEG 画面并回传鼠标/键盘；密码只进入浏览器 WASM，绝不发送给 relay。浏览器一期只走 relay 数据面，桌面客户端才支持 P2P。
- 桌面客户端内置本机浏览器工作台（默认 `http://127.0.0.1:17865/`）：不打开原生窗口也可在浏览器里连接、共享和操作；`Ctrl+Alt+Shift+A` 可召唤或隐藏客户端；关闭原生窗口只会隐藏到后台，真正结束进程只能通过客户端或浏览器中的「彻底退出」。浏览器只监听 `127.0.0.1`，页面自动携带本次进程的一次性令牌。
- 主控端完成 Noise initiator 握手、GUI 显示真实远端画面，并把鼠标、滚轮、键盘事件回传给被控端。
- `enigo` 在 Windows 上完成真实鼠标移动和 Shift 按下/抬起验证；不是只记录事件的测试后端。
- 会话码只负责寻址；密码独立生成，自动密码 16 位、最低 12 位，拒绝纯数字和低多样性密码。
- `Noise_XXpsk3_25519_ChaChaPoly_BLAKE2s` 端到端加密；PSK 由密码和会话码经 Argon2id 派生，relay 不持有密码或 PSK。
- 画面低延迟明文通道（仅原生客户端）：两端均为同版本原生客户端且通过 Hello/Welcome 协商后，普通屏幕画面（整帧与补丁、光标元数据）在中继与 P2P 数据面以 1 字节明文标记 + 明文载荷传输，省去每帧 Noise 加解密开销；键鼠、剪贴板、文件等控制数据仍全部走 Noise 端到端加密。Windows 锁屏/Winlogon 安全桌面帧是例外，始终逐块 Noise 密封并经 relay 发送，不进入明文视频或 P2P 明文路径。浏览器客户端始终加密，被控端 `AURORA_SECURE_VIDEO=1` 可强制全链路加密。
- 文本剪贴板双向同步已接入（GUI 默认开启，headless 需 `--clipboard`，12 KiB 上限，独立阻塞线程）；图片剪贴板同步已实现（PNG、4096×4096 像素/4 MiB 上限）；文件剪贴板未实现。
- 桌面客户端带系统托盘（显示/隐藏、开始/停止共享、重新生成会话码、彻底退出）与登录自启（`--hidden` 静默进入托盘）；`aurora-client host --record <DIR>` 可本地录屏（MJPEG + JSONL 索引）。
- 密码失败在线锁定：host 按房间统计错误密码握手（10 分钟窗口 5/10/20 → 锁定 1/5/30 分钟），`AURORA_HOST_LOCKOUT=off` 可关闭。
- 文件传输（桌面客户端）：controller 可上传本机文件到 host 的接收目录；host 以 `--share-dir` 启动后可把顶层文件提供给 controller 下载。文件内容走当前 Noise 会话加密，单文件 4 GiB、分片 60 KiB；双方单遍流式读取、传输完成后用 `FileDigest` 校验 SHA-256，不再在会话建立或选择文件时预哈希；接收端使用临时文件与原子改名，默认保留 512 MiB 磁盘空间，host 接收目录默认执行 16 GiB 配额；GUI 默认开启（可在「共享选项」关闭），浏览器 `/app` 不支持。

### 功能矩阵

| 功能 | 状态 | 说明 |
| --- | --- | --- |
| relay 房间配对与密文转发 | Windows 已实测 | `/ws`、`/health`、房间配对、真实 WebSocket 测试 |
| 管理员 Web 控制台与浏览器接管 | Windows 已实测 | `/admin` 管理员登录、在线 host/controller 快照、会话码/IP/时长、`/api/admin/*` 受保护接口；可从页面直接进入 `/app` 完成真实 Noise 远控 |
| 浏览器 controller | Windows 已实测 | 同源 `/app`，WASM 内完成 Noise/Argon2id/bincode；收到真实 JPEG，键鼠真实注入；仅 relay 数据面 |
| 本地浏览器工作台与后台运行 | Windows 已实测 | 默认 `127.0.0.1:17865`；浏览器直连、召唤/隐藏客户端、全局快捷键、明确退出；关闭窗口只隐藏到后台 |
| IPv6/IPv4 自适应中继线路 | Windows 已实测 | 主控端和被控端并发探测中继域名的 IPv4/IPv6，按连通性和 WebSocket 延迟选线。延迟接近时沿用已选线路，首次优先 IPv6。开启断线重连后，主控端可在备用线路连续明显更快时自动重连切换；单一 IP 地址直接走对应协议。 |
| UDP rendezvous / NAT 打洞探测 | Windows 本机已实测 | 内嵌于 `aurora-server`（含 `aurora-server probe` / `aurora-client probe`）；真实双进程 `punch_ok`，跨公网 NAT 未验收 |
| P2P 屏幕数据面 | Windows 本机已实测 | 打洞后 QUIC + Noise 承载屏幕帧，失败/5 秒无数据自动回退 relay；跨公网 NAT/弱网未验收 |
| 被控端屏幕采集与 JPEG | Windows 已实测 | `xcap` 真实采集；采集在线程 + 有界 channel 中运行 |
| 主控端 GUI 查看 | Windows 已实测 | 真实帧解码、纹理更新、显示器切换、画质/帧率设置、全屏铺满 |
| 键鼠注入 | Windows 已实测 | `enigo` 真实移动与 Shift 按下/抬起 |
| 会话码 + 独立密码 | 已测试并实测 | 协议层自动测试；真实闭环使用独立密码 |
| 断线重连 | Windows 已实测 | relay 重启后 host 最多 5 次、client 指数退避重连并重新 Noise 握手；认证后 30 秒心跳超时已接入 |
| 多显示器选择 | 部分验证 | `monitor_id` 切换逻辑已接通；只有 1 台显示器实机测过 |
| 多客户端并存 | 已实现 | 同一会话最多 1 个控制端与 3 个观看端，可混用原生与浏览器客户端 |
| 画质/帧率手动设置 | 已实现 | 手动参数可用；编码耗时或整帧写包耗时超过帧预算时按级别下调，压力解除后逐级回升 |
| 慢链路自适应流畅度 | 已实现 | 按实际完成一帧所有分片的写入耗时判断链路压力，不再用“帧大小 × 目标帧率”估算带宽；静态画面和稀疏局部补丁不会被误判为低带宽。编码耗时与写包耗时分别按帧预算触发降档，切换分辨率后的首帧不参与判定，恢复需要连续编码余量 |
| 在线密码失败锁定 | 已实现（host 侧） | relay 仍只有按房间/按 IP 加入限流；host 识别 `AuthFailed` 后按房间锁定：10 分钟窗口 5/10/20 次 → 1/5/30 分钟，可 `AURORA_HOST_LOCKOUT=off` 关闭 |
| tile/变化区域更新 | 已实现并实测 | 64×64 瓦片差分，脏矩形外接框超过画布 65% 时自动退化为整帧；局部补丁在控制端保留画布上合成、仅上传补丁区域；慢链路通过整帧在途许可反向节流，不丢弃单个分片或补丁 |
| 剪贴板文本 | 已实现，待双机验收 | 双向 UTF-8、GUI 默认开启（headless `--clipboard`）、12 KiB 上限 |
| 剪贴板图片 | 已实现，待双机验收 | 双向 PNG、GUI 默认开启、4096×4096 像素与 4 MiB 上限、60 KiB 分片、独立阻塞线程 |
| 文件传输 | 桌面客户端已实现并实测 | 双向，单文件 4 GiB、分片 60 KiB；单遍流式读取，`FileDigest` 传后校验 SHA-256，临时文件原子改名；host 接收目录默认 16 GiB 配额，所有接收端保留 512 MiB 空间；GUI 默认开启；浏览器客户端不支持；仅走 relay 密文通道 |
| 音频、权限管理 | 未实现 | 见 [ROADMAP.md](docs/ROADMAP.md) |
| 录屏 | 已实现 | host `--record <DIR>` 本地 MJPEG 录屏 + `frames.jsonl` 索引 + `recording.json` 摘要（仅 JPEG 视频流） |
| 系统托盘 | 已实现 | 显示/隐藏窗口、开始/停止共享、重新生成会话码、彻底退出；设置页可关闭（默认开启） |
| 开机自启 | 已实现 | 设置页开关，登录后 `--hidden` 后台启动（Windows 注册表 / macOS LaunchAgent / Linux XDG autostart） |
| macOS/Linux | 未实机验证 | 只有代码路径，不能宣称已支持 |
| 安装包、签名、公证、自动更新 | 部分实现 | 多端产物矩阵与 CI 打包见 [PACKAGING.md](docs/PACKAGING.md)；代码签名/公证/自动更新仍未实现 |

---

## 技术栈与架构

| 层 | 技术 / 说明 |
| --- | --- |
| 异步运行时 / 网络 | `tokio 1`（多线程）、`tokio-tungstenite 0.30`（`rustls-tls-webpki-roots`）、`quinn 0.11.12`（QUIC + `rustls-ring`） |
| 服务端 Web / WS | `axum 0.8`（`ws`）、`subtle 2.6`（常量时间比较）、同源静态资源与 PWA |
| 密码学与线协议 | `snow 0.10.2`（`Noise_XXpsk3_25519_ChaChaPoly_BLAKE2s`）、`argon2 0.5`、`sha2 0.10`、`zeroize 1.9`、`bincode 1.3` |
| 桌面 GUI / 渲染 | `eframe 0.31.1` / `egui 0.31.1`、`wgpu 24.0`（DX12 + WGSL，支持 `AURORA_RENDERER=glow` 回退） |
| 视频采集与编解码 | `xcap 0.9.11`（含 Windows WGC）、`mozjpeg 0.10`、`zune-jpeg 0.4.14`、`fast_image_resize 6`、`image 0.25`、可选 FFmpeg H.264 |
| 输入回注与桌面集成 | `enigo 0.6.1`、`tray-icon 0.20`、`auto-launch 0.5`、`clap 4.5`、`windows 0.62` / `windows-sys 0.59` |
| 浏览器端 / 移动端 | `aurora-web-core`（`wasm32-unknown-unknown`）、`aurora-android`（`cargo-apk`，arm64-v8a / armeabi-v7a） |
| 容器化 | `docker/Dockerfile`、`docker/Dockerfile.release`（`linux/amd64` + `linux/arm64` 双架构镜像） |

**11-Member Workspace 依赖拓扑**

```mermaid
flowchart TB
    subgraph Shared["共享协议与传输底座"]
        PROTO["crates/aurora-proto<br/>线协议 / Noise / Argon2id（WASM 兼容）"]
        P2P["crates/aurora-p2p<br/>QUIC / Rendezvous / NAT 打洞 / 双栈传输"]
        P2P --> PROTO
    end

    subgraph Server["服务端"]
        WC["aurora-server/web-core<br/>浏览器 WASM 协议核心"]
        SRV["aurora-server<br/>WS 中继 / 内嵌 P2P / /admin / /app"]
        WC --> PROTO
        SRV --> PROTO
        SRV --> P2P
    end

    subgraph Client["客户端与移动端"]
        CC["crates/aurora-client-core<br/>配置 / Settings / DTO / 消息契约"]
        VID["crates/aurora-video<br/>编解码 / GPU 探测 / wgpu 渲染"]
        VWR["crates/aurora-viewer<br/>ControllerSession / 文件 / 剪贴板 / 光标"]
        HST["crates/aurora-host<br/>抓屏 / 安全桌面 / 键鼠注入 / 录屏"]
        UI["crates/aurora-ui<br/>egui 纯界面库（星雾玻璃）"]
        CLI["aurora-client<br/>桌面入口 / CLI / 托盘 / 本地工作台"]
        AND["crates/aurora-android<br/>Android 控制端 cdylib"]

        CC --> PROTO
        VID --> CC
        VWR --> PROTO
        VWR --> P2P
        VWR --> CC
        HST --> PROTO
        HST --> P2P
        HST --> CC
        HST --> VID
        UI --> CC
        CLI --> PROTO
        CLI --> P2P
        CLI --> CC
        CLI --> VID
        CLI --> VWR
        CLI --> HST
        CLI --> UI
        AND --> PROTO
        AND --> P2P
        AND --> CC
        AND --> VWR
        AND --> UI
    end
```

**运行与数据面拓扑**

```mermaid
flowchart LR
    C["Controller GUI / Android<br/>连接远程"] -->|"WebSocket + JSON / Binary<br/>Create / Join / Payload"| R["aurora-server<br/>只转发密文 + 内嵌 P2P"]
    B["Browser /app (WASM)"] -->|"WebSocket<br/>Noise_XXpsk3 密文"| R
    H["Host（aurora-client host / GUI）<br/>xcap 采集 + enigo 注入"] -->|"WebSocket<br/>Create / Join / Payload"| R
    C <-->|"Noise XXpsk3<br/>端到端加密"| H
    C <==>|"QUIC over punched UDP<br/>+ Noise 加密（P2P 优先）"| H
    C -.->|"UDP rendezvous / STUN"| R
    H -.->|"UDP rendezvous / STUN"| R
```

relay 负责房间配对和密文转发，不参与 Noise 握手。controller 与 host 在 relay 之上完成 Noise 握手，之后每个 `payload` 是一条完整的 Noise transport message。双方配置 P2P 后，打洞成功时屏幕帧走 QUIC over UDP；控制消息始终走 relay。P2P 失败或超时自动回退 relay，详细契约见 [PROTOCOL.md](docs/PROTOCOL.md)。

运行顺序：

1. host 生成会话码和独立密码，向 relay 注册房间。
2. 用户通过可信渠道把会话码和密码交给控制方。
3. controller 加入同一房间，作为 Noise initiator 发起握手。
4. host 采集屏幕，按 `FrameChunk` 分片发送 JPEG；controller 重组、解码并显示。
5. controller 发送 `ControlMessage`；host 校验并注入。

### 为什么按 Crate（包）划分 —— Cargo Workspace 多 Crate 并行

**为什么采用 Cargo Workspace 多 Crate 并行（最常见、ROI 最高的 Rust 编译加速手段）**

Cargo 的并行调度与增量缓存最小单元是 **Crate（包）**，而不是单个 `.rs` 文件。单 Crate 的前端类型检查、借用检查和过程宏展开都是单线程的，改动任意一行代码都会使整个 Crate 失效重编。将其拆分为**宽而扁平的 DAG（有向无环图）**后，上游 Crate 只要生成轻量 `.rmeta` 元数据，下游 Crate 即可立即并行编译，无需等待上游 LLVM codegen 完成。再配合 `default-members`、`[target.'cfg(...)'.dependencies]` 和分层 Profile（`[profile.dev]` 开启 `debug = "line-tables-only"` 与依赖 `opt-level = 2`、`[profile.release-fast]` 快速发布检查、`[profile.release]` 使用 `thin LTO` 即 `lto = "thin"`），即可在不牺牲运行性能的前提下显著缩短增量与全量构建时间。

**为什么 `aurora-desk` 恰好拆分为这 11 个 Crate**

历史版本存在两大瓶颈：一是旧 `aurora-client` 高达 1.25 MB（其中 `app_controller.rs` 单文件 299 KB / 7,017 行），把 5 套重型技术栈耦合在一起且同时输出 `bin` 与 `cdylib` 造成双重链接；二是旧 `aurora-common` 将纯协议类型与 `quinn`/`tokio` 绑定，无法直接复用至浏览器 WASM。按职责重切为 `default-members = ["aurora-server", "aurora-client"]` 的 11 个 Crate 后，边界与收益如下：

```mermaid
flowchart BT
    subgraph L0["L0: 零 tokio / GUI 底座（1-2s .rmeta）"]
        PROTO["aurora-proto<br/>WASM 兼容"]
        CC["aurora-client-core<br/>Settings / UiSnapshot / UiCommand"]
    end

    subgraph L1["L1: 5 路多核并行层"]
        P2P["aurora-p2p<br/>quinn / STUN"]
        WEB["aurora-web-core<br/>WASM cdylib"]
        VID["aurora-video<br/>wgpu / mozjpeg"]
        HOST["aurora-host<br/>xcap / enigo / Win32"]
        UI["aurora-ui<br/>383 KB 纯 egui"]
    end

    subgraph L2["L2: 共享控制端库与 3 个交付目标"]
        SRV["aurora-server<br/>bin · default-members"]
        VWR["aurora-viewer<br/>桌面 + Android 共享"]
        CLI["aurora-client<br/>bin + UAC build.rs · 无 cdylib · default-members"]
        AND["aurora-android<br/>cdylib: aurora_client_lib · 跳过 Host/Axum/托盘"]
    end

    PROTO --> P2P
    PROTO --> WEB
    PROTO --> CC
    PROTO --> SRV
    P2P --> SRV
    P2P --> VWR
    P2P --> HOST
    CC --> VID
    CC --> HOST
    CC --> UI
    CC --> VWR
    VID --> VWR
    VID --> HOST
    VWR --> CLI
    HOST --> CLI
    UI --> CLI
    VWR --> AND
    UI --> AND
```

| 层级 / Crate | 隔离的重型依赖或解耦边界 | 直接收益 |
| --- | --- | --- |
| `crates/aurora-proto` | 零 `tokio`/`quinn`，纯线协议 / Noise / Argon2id，WASM 兼容 | 1–2s 生成 `.rmeta`，由服务端、桌面端及 `aurora-web-core` WASM 三端复用 |
| `crates/aurora-p2p` | 隔离 `quinn`、rendezvous、STUN/NAT 打洞与双栈传输 | 协议改动不拖累 QUIC 栈重编，WASM 端彻底零引入 |
| `aurora-server/web-core` | 浏览器 WASM `cdylib`，仅复用 `crates/aurora-proto` | 与桌面/服务端完全解耦，构建体积极小 |
| `aurora-server` | WS 中继 + 内嵌 P2P + `/admin` + `/app` 服务端 `bin` | 与客户端 GUI/抓屏/视频栈彻底隔离，双架构 Docker 构建更轻快 |
| `crates/aurora-client-core` | 下沉配置、`Settings` 仓库、DTO 与 `UiSnapshot`/`UiCommand` 契约 | 打破旧 `model <-> video/clipboard` 循环依赖，让 `aurora-p2p`/`aurora-video`/`aurora-host`/`aurora-ui` 实现 5 路并行 |
| `crates/aurora-video` | 隔离 `wgpu 24`、`mozjpeg`、`fast_image_resize`、D3D11、FFmpeg H.264 | 改 UI 或网络层时完全跳过重型图形与编解码编译 |
| `crates/aurora-viewer` | 封装 `ControllerSession`、文件传输、剪贴板、光标 | 桌面端与 Android 端直接共享同一套控制端会话逻辑 |
| `crates/aurora-host` | 仅桌面端：`xcap`、`enigo`、Win32 安全桌面、`HostSession`、录屏 | Android 与 WASM 完全绕开平台抓屏和键鼠注入依赖 |
| `crates/aurora-ui` | 383 KB 纯 `egui` 界面库 | 无重型 I/O 或媒体依赖，改界面秒级重编 |
| `aurora-client` | 桌面纯 `bin`（`aurora-client` 与 `aurora-smoke`）、CLI、托盘、本地 Axum 控制台、Windows UAC `build.rs`，**无 `cdylib`** | 消除旧版 `bin`/`cdylib` 双重链接开销，保持桌面入口薄而清晰 |
| `crates/aurora-android` | Android 纯 `cdylib`（`aurora_client_lib`），跳过 `aurora-host`/`axum`/托盘 | 避免在 NDK 构建中拉入桌面专属栈，仅编译移动端必需路径 |

**增量与跨目标构建收益**

- **改 UI 秒级反馈**：调整 `crates/aurora-ui`（383 KB 纯 `egui`）仅重编 `aurora-ui` 并完成薄链接，完全跳过 `wgpu`、`mozjpeg`、`xcap` 与 `quinn`。
- **`.rmeta` 流水线并行**：修改 `crates/aurora-proto` 后约 1–2s 产出 `.rmeta`，`aurora-p2p`、`aurora-server`、`aurora-web-core` 与客户端各 Crate 即可并行推进，不被 LLVM codegen 阻塞。
- **默认构建跳过无关目标**：`default-members = ["aurora-server", "aurora-client"]` 让日常桌面构建直接跳过 `aurora-server/web-core`（WASM）与 `crates/aurora-android`（NDK）；`aurora-client` 去掉 `cdylib` 消除双重链接，`aurora-android` 省去 `aurora-host`/`axum`/托盘。
- **分层 Profile 兼顾速度与体积**：`[profile.dev]` 采用 `debug = "line-tables-only"` 与依赖 `opt-level = 2`（保证音视频/UI 调试流畅且增量快），`[profile.release-fast]` 用于快速验证发布行为，`[profile.release]` 启用 `thin LTO`（`lto = "thin"`）输出生产产物。

---

## 服务端控制台、浏览器客户端与本地工作台

### 服务端组成

| 组件 | 入口 | 作用 | 状态 |
| --- | --- | --- | --- |
| `aurora-server`（HTTP / WS） | `ws://.../ws`、`/health`、`/`、`/admin`、`/app`、`/api/info`、`/api/status`、`/api/admin/*`、`/assets/*` | 房间配对、1 host + 最多 4 客户端、Noise 密文转发、限流与清理；管理员登录、在线客户端列表、浏览器远控入口与公共状态接口 | 已实现并实测 |
| `aurora-server`（内嵌 P2P） | UDP `0.0.0.0:8765`（`AURORA_P2P_BIND` 可覆盖） | 交换双方公网 UDP endpoint、基础 STUN Binding、辅助 NAT 打洞；打洞后可承载 QUIC + Noise 屏幕数据面 | 已实现，`/health` 返回 `p2p` 状态；跨公网 NAT 待验收 |
| `aurora-server probe` / `aurora-client probe` | CLI 子命令 | P2P rendezvous 与 UDP 打洞连通性诊断 | 已实现 |

不包含：多用户账号与权限体系、持久化设备目录、连接审批后台、TURN 中继、多租户云管理、安装包分发。当前只有一个管理员账号，在线成员来自 relay 房间实时快照，不是持久设备管理后台。详细边界见 [ARCHITECTURE.md](docs/ARCHITECTURE.md) 与 [ROADMAP.md](docs/ROADMAP.md)。

### 同源 Web 页面（无需外部 CDN，离线可用）

| 路径 | 用途 |
| --- | --- |
| `http://<relay>/` 或 `http://<relay>/admin` | 管理员登录与在线客户端控制台；登录后 3 秒轮询受保护快照，也可输入会话码/密码打开浏览器远控 |
| `http://<relay>/app` | 浏览器 controller：可独立输入 relay、会话码、密码，也可接收管理员页面的一次性凭据交接 |
| `http://127.0.0.1:17865/`（桌面客户端本机工作台） | 无需打开原生窗口即可连接、共享、召唤/隐藏客户端与彻底退出；仅监听回环地址并自动注入一次性令牌 |

管理员登录后可看到服务名、版本、协议版本（当前 `PROTOCOL_VERSION = 7`）、运行时长、房间数/上限、活跃 host/controller、P2P 统计与最近活动，以及每个房间的 host/controller 角色、完整会话码、来源 IP 和连接时长。relay 仍无法看到密码、PSK、密钥、设备名、画面或输入。所有动态文本使用 `textContent`，不使用 `innerHTML`；登录尝试按来源 IP 限制为 5 分钟 8 次，会话 Cookie 为 `HttpOnly + SameSite=Strict`，HTTPS 反向代理下自动加 `Secure`。

管理员控制台使用两个独立秘密：

- `AURORA_ADMIN_USERNAME`：管理员账号，默认 `admin`。
- `AURORA_ADMIN_PASSWORD`：管理员密码，1–128 个字符；未设置时优先读取持久化配置（`AURORA_ADMIN_CONFIG`），均缺失时使用内置默认密码并强制首次登录修改密码。
- 被控端密码由 host 生成/指定，与管理员密码不是同一个值。管理员选择会话后仍必须输入被控端密码，relay 不会保存或转发明文密码。

WASM 核心可离线重建：

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\build-web-core.ps1
```

当前浏览器客户端限制：

- 只支持 relay 数据面，浏览器 P2P 未实现；桌面客户端才支持 UDP P2P。
- 更新 host 与 relay 后，同一会话码最多接入 4 个客户端。主席位可控制键鼠，其余 3 个席位可观看和调节各自的画质。每条连接独立握手，输入、剪贴板、文件传输和 P2P 只开放给主席位。
- 浏览器版本不提供剪贴板、文件传输和显示器选择；默认使用首个显示器。
- 已在 Windows 上实测 Chromium（Edge）与 Firefox 的控制台和浏览器客户端；Firefox 客户端也收到真实 `1600×900` JPEG 帧。Safari 未实机验收，不作兼容性承诺。

---

## 支持的平台

| 平台 | 采集 | 注入 | 当前验证状态 |
| --- | --- | --- | --- |
| Windows 10/11（x64 / ARM64 实验性） | `xcap`（优先 WGC 持续会话） | `enigo` | ✅ 唯一完成真实采集/注入/GUI 回环验证的平台 |
| macOS（Universal: Intel + Apple Silicon） | 启动时请求「屏幕录制」授权 | 启动时请求「辅助功能」授权 | ⚠️ CI 构建（`continue-on-error`），未实机验证 |
| Linux X11（x64 / arm64 / armv7 / musl 服务端） | 代码路径存在 | 代码路径存在 | ⚠️ CI 构建（x64 必选；ARM/musl 服务端或实验性），未实机验证 |
| Linux Wayland | 需 portal 适配 | 通常受限 | ❌ portal 未实现，未实机验证 |
| Android（arm64-v8a / armeabi-v7a） | —（控制端） | 触控远程控制 | ⚠️ CI 构建 APK（`aurora-android`），控制端专用 |
| Web PWA（`/app`） | —（控制端） | 键鼠回传 | ✅ Windows Edge / Firefox 实测；Safari 未实机验收 |

Windows 上的任务管理器等管理员窗口由被控端在程序启动时集中请求一次 UAC 授权，运行期间不再弹窗（可在设置中关闭）。同一次授权还会把随客户端分发的 `aurora-secure-service.exe`（或客户端内嵌安全桌面服务入口）安装到 `%ProgramFiles%\Aurora Desk`，注册为 LocalSystem 自动启动服务，用于在 `Win+L` 锁屏、UAC 安全桌面等场景下采集 Winlogon 安全桌面并转发真实键鼠输入；被控端开启远程键鼠时，主控端可完整查看画面并直接进行键鼠操作。受保护视频的采集仍取决于 Windows 版本与内容保护策略。服务需要管理员权限安装，可用 `--uninstall` 卸载。该锁屏路径需在目标 Windows 版本上完成真实 `Win+L` 验收，不能仅以同机回环截图替代。
坐标语义是“采集帧内归一化 0..1”，host 再映射到 DPI 缩放后的逻辑桌面坐标；不要描述为物理像素。详见 [PLATFORM.md](docs/PLATFORM.md)。

---

## 构建

需要 Rust **1.89+**（`edition = "2021"`；验证环境为 `rustc 1.97.1`）。默认 `default-members` 为 `aurora-server` 和 `aurora-client`，日常开发跳过 WASM 与 Android cdylib。

### Windows（MSVC）

```powershell
# 建议将 target 目录放到空间充足的磁盘
$env:CARGO_TARGET_DIR = 'E:\Codex\2026-11-28\f-codex\work\aurora-build'
cargo build --release -p aurora-server --bin aurora-server
cargo build --release -p aurora-client --bin aurora-client --bin aurora-smoke
```

### macOS（Universal）

```bash
rustup target add wasm32-unknown-unknown aarch64-apple-darwin x86_64-apple-darwin
cargo build -p aurora-web-core --target wasm32-unknown-unknown --release
cp target/wasm32-unknown-unknown/release/aurora_web_core.wasm aurora-server/assets/aurora_core.wasm
cargo build --release -p aurora-server --bin aurora-server --target aarch64-apple-darwin
cargo build --release -p aurora-server --bin aurora-server --target x86_64-apple-darwin
cargo build --release -p aurora-client --bin aurora-client --target aarch64-apple-darwin
cargo build --release -p aurora-client --bin aurora-client --target x86_64-apple-darwin
```

### Linux（x64 / musl / ARM 交叉编译）

```bash
# 原生 x64
bash scripts/ci-build-linux.sh linux-x64

# 静态链接服务端（musl）
rustup target add x86_64-unknown-linux-musl
cargo build --release --target x86_64-unknown-linux-musl -p aurora-server --bin aurora-server

# ARM64 / ARMv7 服务端交叉编译
bash scripts/ci-cross-build-linux.sh aarch64-unknown-linux-gnu aurora-server-linux-arm64
bash scripts/ci-cross-build-linux.sh armv7-unknown-linux-gnueabihf aurora-server-linux-armv7
```

### Android APK 与 Web WASM

```powershell
# 离线重建浏览器 WASM 核心（同步至 aurora-server/assets/aurora_core.wasm）
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\build-web-core.ps1

# 构建 Android 控制端 APK（需要 Android SDK/NDK r26 与 cargo-apk 0.10.0）
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\build-android.ps1 -Abi all
```

### 质量门

```powershell
cargo check --workspace --offline
cargo test --workspace --offline
cargo fmt --all -- --check
cargo build --workspace --release --offline
```

---

## 预编译 / 跨平台产物

- **Releases**：<https://github.com/shuying-code/aurora-desk/releases>
- **统一发布工作流**：[`.github/workflows/release.yml`](.github/workflows/release.yml)（`Release Build`）支持 `workflow_dispatch` 手动触发与 `vXX.XX.XX` 标签触发，自动生成递增版本号与 `SHA256SUMS.txt` 并附加到 Release。产出矩阵：
  - Windows x64（`aurora-server-windows-x64.zip`、`aurora-client-windows-x64.zip`）与实验性 Windows ARM64
  - macOS Universal（`aurora-server-macos-universal.tar.gz`、`aurora-client-macos-universal.tar.gz`，内含 ad-hoc 签名的 `Aurora Desk.app`）
  - Linux x64（服务端/客户端 `tar.gz`）、静态链接服务端 `aurora-server-linux-x64-musl.tar.gz`、ARM64 / ARMv7 服务端（与实验性客户端）
  - Android 控制端 APK（`aurora-desk-viewer-arm64.apk`、`aurora-desk-viewer-armeabi-v7a.apk`）
  - Web PWA bundle（`aurora-web-mobile.zip`）
  - Docker 双架构镜像（`linux/amd64` + `linux/arm64`）与 OCI 归档（`aurora-server-image.tar`）
- **容器镜像（GHCR）**：

```bash
docker pull ghcr.io/shuying-code/aurora-desk/aurora-server:latest
docker run --rm -p 8765:8765 -p 8765:8765/udp \
  -e AURORA_ADMIN_PASSWORD='<至少 12 位的管理员密码>' \
  ghcr.io/shuying-code/aurora-desk/aurora-server:latest
```

也可从源码构建容器镜像（位于 `docker/Dockerfile`，发布镜像复用 CI 二进制位于 `docker/Dockerfile.release`）：

```bash
docker build -t aurora-server -f docker/Dockerfile .
```

各产物的用法、安装方式与签名现状见 [PACKAGING.md](docs/PACKAGING.md)。

---

## 使用

### 前置条件

- Windows 10/11 桌面会话；当前实机验证环境为 Windows 11 `10.0.26200`。
- Rust 清单最低版本为 `1.89`；近期验证使用 `rustc 1.97.1`。
- Windows GUI 默认使用 `wgpu` 的 D3D12 后端，避免旧 AMD OpenGL 驱动（`atio6axx.dll`）闪退；如遇兼容问题，可设置 `AURORA_RENDERER=glow` 临时回退到 OpenGL。
- relay 默认监听 `0.0.0.0:8765`（同时支持 UDP `8765` 内嵌 P2P）；经 TLS 反向代理暴露到公网时，把 `AURORA_BIND` 改为 `127.0.0.1:8765` 并使用 `wss://`。

### 1. 启动服务端（`aurora-server`）

```powershell
$env:AURORA_BIND = '127.0.0.1:18765'
$env:AURORA_MAX_ROOMS = '32'
$env:AURORA_P2P_BIND = '127.0.0.1:18766'
$env:AURORA_ADMIN_USERNAME = 'admin'
$env:AURORA_ADMIN_PASSWORD = '<至少 12 位的管理员密码；不要与 host 配对密码相同>'
# 仅当 relay 只接受可信反向代理访问时再设置；用于按真实客户端 IP 限流
# $env:AURORA_TRUST_PROXY = '1'
cargo run -p aurora-server --offline
```

随后打开 `http://127.0.0.1:18765/admin` 登录控制台。管理员密码通过环境变量注入，不要提交到仓库、写入日志或放进公开截图。HTTPS 反向代理部署还需设置 `X-Forwarded-Proto`，否则管理员 Cookie 不会带 `Secure`。Windows 也可直接使用根目录的 `start-server.bat` 启动预编译服务端。

### 2. P2P 连通性探测（`probe` 子命令）

```powershell
# 服务端或客户端均内置 probe 子命令
aurora-server probe --server 127.0.0.1:18766 --code 123456789 --role host --timeout 10
aurora-client probe --server 127.0.0.1:18766 --code 123456789 --role controller --timeout 10
```

两端均打印 `local=... observed=... peer=...` 与 `punch_ok source=...` 即表明 rendezvous 与 UDP 打洞探测可用（不代表公网对称 NAT 直连成功）。

### 3. 启动无头被控端（`aurora-client host`）

默认只打印会话码和掩码密码；本机需要完整密码配对时显式加 `--show-password`。密码推荐用 `--password-stdin` 或 `--password-file <仅本人可读的文件>` 传入；`--password <值>` 会出现在命令行，不建议使用：

```powershell
'<配对密码>' | cargo run -p aurora-client --offline -- host --relay ws://127.0.0.1:18765 --password-stdin --fps 30
```

- 剪贴板同步：GUI 默认开启；headless host 需加 `--clipboard`（文本上限 12 KiB，图片 PNG 4096×4096 / 4 MiB）。
- 本地录屏：加 `--record <DIR>`，写入 `00000001.jpg …`、`frames.jsonl` 与 `recording.json`（H.264 会话跳过）。
- 文件传输：GUI 默认开启；headless host 用 `--receive-dir <目录>` 与 `--share-dir <目录>`，`--receive-quota-gb` 默认 16（`0` 表示不设总量上限，仍保留 512 MiB 空间）。

### 4. 使用 `aurora-smoke` 冒烟验证

```powershell
$env:AURORA_CODE = '<host 输出的会话码>'
$env:AURORA_PASSWORD = '<完整配对密码>'
cargo run -p aurora-client --bin aurora-smoke --offline -- `
  --relay ws://127.0.0.1:18765 `
  --output E:\Codex\2026-11-28\f-codex\outputs\aurora-smoke-frame.png `
  --timeout 30
```

支持 `--relay`、`--code`、`--password`、`--output`、`--timeout`、`--p2p IP:PORT --require-p2p`、`--upload <文件>`、`--download <文件名> --download-dir <目录>`。

### 5. 启动桌面 GUI

```powershell
cargo run -p aurora-client --offline
```

首次启动会要求填写中继服务器 IP（自动补 `ws://`、默认端口 `8765` 和 `/ws`）。关闭原生窗口只隐藏到后台并保留本地浏览器工作台（`http://127.0.0.1:17865/`）；`Ctrl+Alt+Shift+A` 可召唤或隐藏窗口；`aurora-client --hidden` 启动时静默驻留后台；客户端或浏览器中的「彻底退出」为唯一正常退出入口。Windows 下 `aurora-client.exe` 为 GUI 子系统链接，无黑框；从终端调用 `host` / `probe` 时自动挂回父控制台。

更多图文步骤见 [用户操作手册](docs/USER_GUIDE.md)。

---

## 配置

以下环境变量均来自源码实读（`aurora-server`、`aurora-client` 及相关 crates）：

| 变量 | 适用组件 | 说明 |
| --- | --- | --- |
| `AURORA_BIND` | `aurora-server` | HTTP / WebSocket 监听地址（默认 `0.0.0.0:8765`） |
| `AURORA_MAX_ROOMS` | `aurora-server` | 最大并发房间数（代码默认 `4096`） |
| `AURORA_TRUST_PROXY` | `aurora-server` | 设为 `1`/`true`/`yes`/`on` 时信任反向代理头（`X-Forwarded-For` / `X-Forwarded-Proto`） |
| `AURORA_ALLOWED_ORIGINS` | `aurora-server` | 允许的 WebSocket Origin 白名单（逗号分隔） |
| `AURORA_ADMIN_USERNAME` | `aurora-server` | 管理员账号（默认 `admin`，1–64 字符） |
| `AURORA_ADMIN_PASSWORD` | `aurora-server` | 管理员密码（1–128 字符；未设时读取持久化配置或使用需首登修改的默认密码） |
| `AURORA_ADMIN_CONFIG` | `aurora-server` | 持久化管理员凭据文件路径 |
| `AURORA_P2P_ENABLED` | `aurora-server` | 设为 `0`/`false`/`off` 可关闭内嵌 UDP rendezvous |
| `AURORA_P2P_BIND` | `aurora-server` | 内嵌 UDP rendezvous 监听地址（默认 `0.0.0.0:8765`） |
| `AURORA_P2P_MAX_ROOMS` | `aurora-server` | P2P 会合最大房间数 |
| `AURORA_P2P_ROOM_TTL_SECS` | `aurora-server` | P2P 会合房间过期秒数 |
| `AURORA_RENDERER` | `aurora-client` | Windows 渲染后端（默认 `wgpu` D3D12；`glow` 回退 OpenGL） |
| `AURORA_VSYNC` | `aurora-client` | 垂直同步开关 |
| `AURORA_SECURE_VIDEO` | `aurora-host` | 设为 `1` 时强制全部视频帧走 Noise 端到端加密（禁用明文低延迟通道） |
| `AURORA_HOST_LOCKOUT` | `aurora-host` | 设为 `off` 可关闭 host 侧按房间的错误密码锁定 |
| `AURORA_AUTO_P2P` | `aurora-host` / `viewer` | 自动 P2P 协商开关 |
| `AURORA_FFMPEG` | `aurora-video` | 自定义 `ffmpeg` 可执行文件路径 |
| `AURORA_H264_GOP` / `AURORA_H264_MAX_BITRATE` | `aurora-video` | H.264 编码 GOP 与最大码率覆盖 |
| `AURORA_START_PAGE` | `aurora-ui` | 调试/截图初始页面（`connect` / `share` / `settings`） |
| `AURORA_MASK_SECRETS` | `aurora-ui` | 设为 `1` 时遮罩界面密码（截图用） |
| `AURORA_RELAY` / `AURORA_CODE` / `AURORA_PASSWORD` / `AURORA_P2P` / `AURORA_REQUIRE_P2P` / `AURORA_SMOKE_OUTPUT` / `AURORA_DOWNLOAD_DIR` | `aurora-smoke` | 冒烟测试工具参数环境变量 |
| `RUST_LOG` | 全部 | 日志过滤级别（默认服务端 `aurora_server=info,warn`） |

---

## 工作区与数据目录

| 平台 | 日志 / 配置 / 数据路径说明 |
| --- | --- |
| Windows | 日志：`%APPDATA%\AuroraDesk\logs\aurora-client.log`；安全桌面服务：`%ProgramFiles%\Aurora Desk`；配置与最近连接位于用户配置目录（`%APPDATA%`） |
| macOS | 遵循 `~/Library/Application Support` 与 `HOME` 标准目录；开机自启为 LaunchAgent |
| Linux | 遵循 `$XDG_CONFIG_HOME` / `$XDG_STATE_HOME`；开机自启为 XDG autostart `.desktop` |
| 文件传输 | 由用户显式指定的 `--receive-dir` / `--share-dir` 或 GUI 设置目录管理；接收端使用临时文件 `.aurora-part-*` 原子改名，默认配额 16 GiB、保留 512 MiB 空间 |

---

## API 概览

### `aurora-server` HTTP / WebSocket 端点

| 协议 / 方法 | 路径 | 认证 | 说明 |
| --- | --- | --- | --- |
| `GET` | `/`、`/admin` | 公开页面 | 管理员登录与在线客户端控制台 |
| `GET` | `/app` | 公开页面 | 浏览器 WASM 远控客户端 |
| `GET` | `/health` | 公开 | 存活探针与内嵌 P2P 统计状态 |
| `GET` | `/api/info` | 公开 | 服务名与协议版本 JSON |
| `GET` | `/api/status` | 公开 | 聚合运行状态（不含会话码或成员详情） |
| `GET` | `/api/admin/session` | 公开 | 查询管理员登录启用状态与当前 Cookie 会话 |
| `POST` | `/api/admin/login` | 公开（按 IP 限流） | 管理员登录，签发 `HttpOnly + SameSite=Strict` Cookie |
| `POST` | `/api/admin/logout` | Cookie | 退出管理员会话 |
| `POST` | `/api/admin/change-password` | Cookie | 修改管理员密码（含默认密码首登强制改密） |
| `GET` | `/api/admin/overview` | 管理员 Cookie | 返回在线会话、成员角色、完整会话码、来源 IP 与 P2P 统计 |
| `GET` | `/ws` | 房间配对 + Noise | WebSocket 信令与密文/低延迟视频帧转发 |
| `GET` | `/assets/{name}`、`/assets/icons/{name}`、`/manifest.webmanifest`、`/sw.js`、`/favicon.ico` | 公开 | 同源前端静态资源、WASM 核心与 PWA 清单 |

### 桌面客户端本地浏览器工作台（仅 `127.0.0.1`）

| 方法 | 路径 | 说明 |
| --- | --- | --- |
| `GET` | `/`、`/assets/app.css`、`/assets/app.js` | 本地控制台页面（自动携带一次性进程令牌） |
| `GET` | `/api/snapshot` | 读取当前客户端状态快照 |
| `GET` | `/api/frame` | 读取当前预览画面 |
| `POST` | `/api/command` | 发送控制指令（连接/共享/显示或隐藏窗口/彻底退出） |

### P2P Rendezvous / STUN（UDP）

- 默认同端口 UDP `8765`（可由 `AURORA_P2P_BIND` 修改）：按会话码交换双方公网 UDP endpoint、兼容标准 STUN Binding（`XOR-MAPPED-ADDRESS`），辅助 UDP 打洞后交由 Quinn 建立 QUIC + Noise 加密数据面。

---

## 项目结构

仓库为 **11-member 并行 Cargo Workspace**：

```text
aurora-desk/
├─ Cargo.toml                     # Workspace 根清单（default-members: aurora-server, aurora-client）
├─ Cargo.lock
├─ README.md                      # 简体中文说明（另有 README.en / zh-TW / ja / ko / ru / es / fr / de / pt-BR）
├─ rustfmt.toml
├─ start-server.bat               # Windows 一键启动服务端脚本
├─ crates/
│  ├─ aurora-proto/               # 纯线协议包：DTO、bincode 编解码、Noise/Argon2 握手（零 tokio/quinn，WASM 兼容）
│  ├─ aurora-p2p/                 # P2P 传输层：QUIC、Rendezvous 信令、NAT 打洞与双栈 SessionTransport
│  ├─ aurora-client-core/         # 客户端纯契约底座：配置、Settings 仓储、DTO 与 UI/Session 消息契约
│  ├─ aurora-video/               # 视频管线：编解码、GPU 探测、wgpu NV12 渲染器（FFmpeg/mozjpeg/D3D11）
│  ├─ aurora-viewer/              # 控制端核心（桌面与 Android 共享）：ControllerSession、文件传输、剪贴板与光标
│  ├─ aurora-host/                # 被控端核心（仅桌面）：抓屏、安全桌面、键鼠注入、HostSession 与录屏
│  ├─ aurora-ui/                  # 纯界面库：egui 主题、星雾玻璃/星空背景、控件与主界面
│  └─ aurora-android/             # Android 控制端动态库入口（cdylib，无 Host / 无 Axum / 无 Tray）
├─ aurora-server/
│  ├─ Cargo.toml
│  ├─ README.md                   # 服务端模块说明
│  ├─ assets/                     # 同源 Web 控制台、PWA 资源与 aurora_core.wasm
│  ├─ web-core/                   # 浏览器端 WASM 协议核心（Workspace 成员）
│  └─ src/                        # main.rs、config/、model/、repository/、service/、controller/
├─ aurora-client/
│  ├─ Cargo.toml
│  ├─ README.md                   # 客户端模块说明
│  ├─ build.rs                    # 内嵌离线 docs/*.md 与 Windows UAC Manifest
│  └─ src/                        # main.rs、desktop_backend.rs、bin/smoke.rs、controller/（cli + background）
├─ docker/
│  ├─ Dockerfile                  # 源码构建镜像
│  └─ Dockerfile.release          # CI 复用二进制组装多架构镜像
├─ scripts/
│  ├─ build-web-core.ps1          # 离线重建浏览器 WASM 核心
│  ├─ build-all.ps1               # 本地打包脚本
│  ├─ build-all-split.ps1         # 服务端/客户端拆分打包脚本
│  ├─ build-android.ps1           # Android APK 打包脚本
│  ├─ ci-build-linux.sh           # Linux 原生构建脚本
│  └─ ci-cross-build-linux.sh     # Linux ARM64/ARMv7 交叉编译脚本
├─ docs/                          # 架构、协议、安全、部署、打包、平台、测试与用户手册
└─ .github/workflows/release.yml  # 统一多端发布工作流（Release Build）
```

---

## 验收

### 状态分层

#### 已实现并自动测试

| 范围 | 说明 |
| --- | --- |
| `aurora-proto` 协议与密码学 | 31 个测试，覆盖会话码/密码、Argon2id、Noise 握手、错误密码失败（responder 侧 `AuthFailed` 分类）、P2P session id、FrameGate 代际去重、整帧与 `FrameRect` 局部帧重组、矩形边界校验、剪贴板图片分片重组/越界/乱序/超时、图片分片切分、路径净化、文件分片线宽、`FileDigest` 往返等 |
| 文件传输状态机 | 11 个测试，覆盖路径穿越/保留名拒绝、临时文件原子改名、长度与 SHA-256 校验、延迟摘要校验、目录配额/剩余空间拒绝、乱序/超限分片拒绝、哈希失败清理、发送分片边界与共享目录过滤 |
| relay 房间、转发与 Web 服务 | 25 个测试，包含真实 WebSocket 生命周期、加入/满房、密文 payload 转发、持续视频分片不被限流、按房间/按来源 IP 加入尝试限流、单 IP 活跃房间与建房配额、默认回环绑定与非回环告警、可选 P2P 健康状态、同源 HTML/CSS/JS/WASM/PWA 资源、`/api/status` 不泄漏秘密、管理员登录/登出与限流、受保护在线客户端快照、Secure Cookie、12 个并发状态请求 |
| `aurora-p2p` rendezvous、STUN、打洞与 QUIC 数据面 | 19 个测试，覆盖探测帧编解码、房间配对、nonce 换代、房间过期、房间上限、按 IP 限流（含畸形包消耗令牌）、畸形/超长 UDP 包拒绝、STUN Binding（IPv4/IPv6）、UDP punch 双向收包与 Windows UDP 错误处理、打洞后 QUIC + Noise 往返、错误 session id 拒绝、60 KiB 多 datagram 分片 |
| 文本+图片剪贴板桥接 | 4 个测试，覆盖空文本、超限文本与 12 KiB 边界、PNG 无损往返、超大图片降采样到 4 MiB 内、畸形图片双向拒绝 |
| host 采集/编码/输入映射/CLI/录屏/锁定 | 47 个测试，包含 64×64 瓦片脏矩形检测与阈值判定、SIMD 投递分辨率缩放、局部帧分片元数据、负显示器偏移、DPI 逻辑坐标映射、JPEG 下采样、整帧分片时间戳一致、按键日志脱敏、密码掩码、密码来源互斥、P2P ACK 超时，以及录屏整帧/局部补丁合成、越界补丁拒绝、画布重置、H.264 跳过、密码失败锁定策略（阈值/升级/滑窗/禁用） |
| client 设置/输入/传输/本地浏览器工作台 | 39 个测试，覆盖整帧/局部帧分类与画布重建、zune-jpeg 快速解码对等校验、设置钳制、按键映射、可打印快捷键、AltGr、重连帧序号、心跳超时判定、P2P 失败/超时回退、双路径去重、剪贴板旧配置迁移、relay URL、Welcome 版本/会话码校验、本地浏览器令牌注入、后台命令序列化与鼠标命令校验 |
| `aurora-video` FFmpeg H.264 编解码 | 14 个测试（13 通过 + 1 忽略），覆盖 ffmpeg 发现规则、加速器探测、参数模板与帧超时 |
| `aurora-web-core` 浏览器 WASM 加密核心 | 3 个测试，覆盖 Rust/WASM 固定向量、Noise 握手与 Hello/Welcome/多分片 JPEG/鼠标控制互通、原生 RNG 桥接 |
| workspace 质量门 | `cargo check --workspace --offline`、`cargo test --workspace --offline`（206 通过）、`cargo fmt --all -- --check` 均通过 |

#### 已在 Windows 本机真实回环验证

- relay 监听 `127.0.0.1:18765`，host 采集到 `id=65537`、`3840×2160`、`scale_factor=1.5` 的显示器。
- 控制端收到真实 `1280×720` JPEG 帧；基础回环为 `45215` 字节，relay 重启验收中为 `127051` 字节，保存的远端帧 PNG 均为 `1280×720`。
- 局部帧真机验收（`2026-12-07`）：release relay + host + `aurora-smoke --hold 6` 回环，起手全帧 `116687` 字节；hold 阶段 6 秒内收到 36 个 `FrameRect` 局部帧（补丁多为 `128×128`~`512×384`，集中在光标活动区）；输入屏障 0-3 ms，鼠标移动与 Ctrl+C 注入全部为真。
- 输入往返屏障延迟记录为 `3 ms / 2 ms / 5 ms / 0 ms / 1 ms / 1 ms`。
- 鼠标真实移动 `(1340,948) -> (410,316)`，`moved=true`；`ShiftLeft` 按下 `key_injected=true`，抬起 `key_released=true`。
- 可打印组合键真实生效：`Ctrl+C` 的 `ctrl_c_down=true`、`ctrl_c_released=true`。
- host 日志确认 pointer、mouse button、key Down/Up 均已注入，且只记录 `kind` 与字符数，不写按键文本。
- GUI 已真实启动并截图；截图密码用 `AURORA_MASK_SECRETS=1` 遮罩。截图是连接页/被控页，真实远端帧由 smoke 单独保存。
- relay 重启重连实测：首帧 seq=1 后杀掉 relay 并重启，controller 记录 `reconnect attempt=1/2`，重新 Noise 握手成功，host 与 controller 均自动恢复，第二会话收到 `1280×720`、JPEG `127051` 字节的新帧（新会话 seq 重新从 1 开始）。
- P2P 数据面本机实测（历史独立 `aurora-p2p-server` 架构时期记录）：输出 `1600×900` 帧、JPEG `174303` 字节（至少 3 个 60 KiB 分片），`frame via_p2p=true`，client UDP 计数 `sent=94 / received=909`，host `p2p_udp_datagrams_sent=784 / received=84`。
- 服务端控制台真实浏览器实测：Chromium/Edge 与 Firefox 161.0.1 均打开 `/admin`，确认服务名 `aurora-desk-relay`、协议版本正确、uptime 自动刷新、P2P 面板存在、无房间码泄漏、无 console error；两个独立 Edge 实例同时打开时均可显示 `2 / 2` host/controller。Firefox 161.0.1 的 `/app` 客户端也完成 WASM 自检并收到 `1600×900`、JPEG `169377` 字节真实帧。
- 浏览器客户端真实三端实测：relay + host + Edge `/app`，收到 `1600×900`、JPEG `169403` 字节真实帧；鼠标移动改变系统光标，左键 down/up 与 Shift down/up 被 `GetAsyncKeyState` 确认真实注入；页面打开后静置 35 秒仍保持连接且帧数持续增长，无 console error。
- 管理员远控实测（`2026-12-06`）：relay 设置管理员账号后，浏览器登录 `/admin` 看到 `K7P-9RX-M4N` 与 host 在线；点击「接管此会话」自动填入会话码，输入 host 配对密码后当前标签页打开 `/app`，WASM 完成 Noise 握手并显示 `1600×900`、JPEG `156395` 字节真实帧；`/api/admin/overview` 随后为 `hosts=1, controllers=1, can_control=false`，证明第二控制端已被拒绝。
- 文件传输双向实测：relay + host（`--receive-dir` + `--share-dir`）+ `aurora-smoke --upload ... --download ...`，800033 字节上传与 500035 字节下载均完成；两端 SHA-256 与源文件一致，接收目录无 `.aurora-part-*` 临时文件残留。
- 文件传输单遍摘要实测（`2026-12-05`）：协议 v3 的 `FileOffer.sha256` 显示 `pending`，上传 800033 字节、下载 500035 字节完成后由 `FileDigest` 校验 SHA-256，均与磁盘文件一致；接收目录临时文件残留为 0，整轮 smoke 耗时约 2.9 秒。
- 浏览器 `/app` 协议 v3 自检（`2026-12-05`）：Headless Edge 加载同源 WASM，`AuroraCore.selfTest()` 返回 `ok=true`、固定向量哈希 `f63f7294...e1dc92`；relay `/api/status` 返回 `protocol=3`。
- 本地浏览器工作台（`2026-12-06`）：临时端口直接打开 `http://127.0.0.1:17965/` 能自动注入当前令牌并读取快照；隐藏/召唤命令使 `window_visible` 在 `false/true` 间切换；实际发送 `Ctrl+Alt+Shift+A` 可召唤与隐藏；隐藏后保留最小化刷新循环并从任务栏/Alt-Tab 移除，浏览器命令仍可立即唤回；发送窗口关闭请求后进程存活并隐藏到后台；浏览器「彻底退出」后进程退出且监听端口关闭。全程未生成截图。同日复验 `--hidden` 启动：窗口创建即最小化停放在屏幕外且无任务栏按钮，浏览器直连、`show_window` 召唤、快捷键往返切换、`WM_CLOSE` 只隐藏不退出、浏览器「彻底退出」结束进程并释放端口，14 项检查全部通过。

#### 最近验证与证据（核对日期：`2026-12-09`，Windows 11 `10.0.26200`，Rust `1.97.1`）

```text
cargo check --workspace --offline          -> 通过（0 个项目代码警告）
cargo test --workspace --offline           -> 全部通过（共 206 通过）
cargo fmt --all -- --check                 -> 通过
cargo build --workspace --release --offline -> 通过
```

- 打包复验（`2026-12-09`）：Windows x64 服务端/客户端 zip、Android arm64/armeabi-v7a APK 与 Web PWA `aurora-web-mobile.zip` 全量重建并通过自检/apksigner 校验。
- 真实回环证据文件位于历史验收目录：`E:\Codex\2026-12-04\curl-https-api-moark-com-v1-2\outputs\`（含 `aurora-smoke-evidence-2026-12-04.txt`、`aurora-reconnect-evidence-2026-12-04.txt`、`aurora-p2p-evidence-2026-12-04.txt`、`aurora-p2p-data-smoke-2026-12-04.txt`、`aurora-file-smoke-2026-12-05.log`、`aurora-file-transfer-evidence-2026-12-05.txt` 及对应 PNG 截图）。

#### 已实现但仅代码/单测，未跨平台实机 & 已知限制

- macOS 和 Linux 的 `xcap`/`enigo` 路径尚未实机验证；Wayland portal 未实现。
- 多显示器选择逻辑已接通，仅在单显示器环境实测。
- 客户端 `wss://` + rustls 证书校验路径已实现；relay 自身不做 TLS 终止，公网必须经 Caddy/Nginx 等反向代理终止 TLS。
- 文本与图片剪贴板同步待双机实机验收；文件剪贴板未实现。
- 文件传输仅在同机 relay 回环做过双向实测；弱网、断点续传、并发多文件未验收；浏览器客户端不支持文件传输。
- UDP rendezvous/打洞不保证所有 NAT 类型可直连；没有 TURN 中继回退，对称 NAT 或企业防火墙下屏幕流会回退 relay。
- 音频传输、用户账号/设备目录、连接审批后台、代码签名/公证/自动更新尚未实现。
- 安全边界提醒：同源浏览器 `/app` 的 WASM 由 relay 下发，被攻陷的 relay 可篡改前端代码；管理员 Cookie 在反向代理下需配合 `X-Forwarded-Proto` 启用 `Secure`；host 默认仅打印掩码密码，切勿将 `--show-password` 输出贴到公开日志或截图。详见 [SECURITY.md](docs/SECURITY.md)。

---

## 安全要点

- 会话码只用于找到房间，本身不提供机密性，不能替代密码。
- 密码至少 12 个字符；自动生成 16 位混合字符，不用 6 位数字。
- controller 与 host 使用 `Noise_XXpsk3_25519_ChaChaPoly_BLAKE2s`；PSK 由密码和会话码经 Argon2id 派生。
- relay 只看到房间码、密文长度、时序和连接元数据，不能解密 `payload`。
- relay 当前默认限流与约束（见 `aurora-server/src/config/server_config.rs`）：单房间最多 1 个控制端 + 3 个观看席位（需两端与服务端同为新版本）、单房间 60 秒 10 次加入尝试、按来源 IP 60 秒 60 次加入尝试、单 IP 8 个活跃房间 / 10 分钟 20 次建房尝试、默认最大 `4096` 个房间（可用 `AURORA_MAX_ROOMS` 覆盖）、出站有界队列 `128`。
- 反向代理后若要让 relay 按真实客户端 IP 限流，必须显式设置 `AURORA_TRUST_PROXY=1`，并只允许可信代理访问 relay。
- 日志不得记录密码、PSK、会话密钥、屏幕内容或剪贴板内容。
- 文件接收拒绝路径穿越、保留设备名、NUL 与符号链接目标；先写临时文件、校验长度与 SHA-256 后原子改名。

---

## 常见问题（FAQ）

**Q：是否必须部署独立的 P2P 服务端？**
不需要。`aurora-server` 已内置 UDP P2P rendezvous 与基础 STUN Binding（默认同端口 UDP `8765`），单进程即可同时提供中继、控制台与会合信令；可通过 `AURORA_P2P_ENABLED=0` 关闭。

**Q：为什么没有单独的 `aurora-p2p-server` / `aurora-relay` 二进制了？**
架构已重组为统一服务端 `aurora-server`（含 `probe` 子命令）与统一客户端 `aurora-client`（含 `host` / `probe` 子命令）。

**Q：关闭桌面客户端窗口后进程还在运行吗？**
是的。关闭原生窗口会隐藏到系统托盘/后台并保留本地浏览器工作台（`http://127.0.0.1:17865/`）。使用 `Ctrl+Alt+Shift+A` 可召唤窗口，真正退出请点击客户端或浏览器中的「彻底退出」。

**Q：公网部署需要注意什么？**
务必将 `aurora-server` 置于 HTTPS/WSS 反向代理（如 Caddy/Nginx）之后，设置 `AURORA_BIND=127.0.0.1:8765`、`AURORA_TRUST_PROXY=1` 与强 `AURORA_ADMIN_PASSWORD`，并确保代理正确透传 `X-Forwarded-Proto`。

**Q：为什么浏览器端不能用 P2P 或文件传输？**
当前浏览器 WASM 客户端一期仅支持 WebSocket relay 数据面，不提供剪贴板、文件传输和显示器选择；完整功能请使用桌面客户端。

---

## 问题反馈（Issues）

遇到问题或有建议？欢迎通过 GitHub Issues 反馈：<https://github.com/shuying-code/aurora-desk/issues/new/choose>。

- 提交前请附上：版本/构建时间、操作系统、复现步骤、脱敏日志（**切勿提交密码、PSK、会话码截图或私钥**）。
- 如涉及安全漏洞，请先阅读 [SECURITY.md](docs/SECURITY.md)。

---

## 更新摘要

- **11-Crate 并行 Cargo Workspace**：按职责拆分为 `aurora-proto`、`aurora-p2p`、`aurora-server/web-core`、`aurora-server`、`aurora-client-core`、`aurora-video`、`aurora-viewer`、`aurora-host`、`aurora-ui`、`aurora-client`、`aurora-android` 共 11 个成员，编译并行度更高、WASM/桌面/Android 边界清晰。
- **统一发布工作流**：GitHub Actions 统一为单个 [`.github/workflows/release.yml`](.github/workflows/release.yml)（`Release Build`），支持手动触发与 `vXX.XX.XX` 标签触发，并行构建 Windows / macOS Universal / Linux x64 / musl / ARM / Android APK / Web PWA 与 GHCR 双架构镜像，并自动生成 `SHA256SUMS.txt`。
- **全部源码中文注释**：工作区 Rust 源码与脚本已完成中文行级注释，便于阅读与维护。
- **单进程服务端整合**：将 WebSocket relay、UDP P2P rendezvous/STUN、管理员 `/admin` 与内嵌 WASM `/app` 合一为 `aurora-server`；`PROTOCOL_VERSION` 已升至 `7`。

---

## 文档

| 文件 | 内容 |
| --- | --- |
| [docs/USER_GUIDE.md](docs/USER_GUIDE.md) | 用户操作手册 |
| [docs/PROTOCOL.md](docs/PROTOCOL.md) | 协议契约（线协议、Noise、分片与控制消息） |
| [docs/SECURITY.md](docs/SECURITY.md) | 安全模型与威胁边界 |
| [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) | 架构设计 |
| [docs/ARCHITECTURE_V2.md](docs/ARCHITECTURE_V2.md) | V2 低延迟架构与工程化重构方案 |
| [docs/DEPLOYMENT.md](docs/DEPLOYMENT.md) | 部署与 TLS 反向代理配置 |
| [docs/PACKAGING.md](docs/PACKAGING.md) | 多端打包与产物矩阵 |
| [docs/PLATFORM.md](docs/PLATFORM.md) | 平台支持说明（Windows / macOS / Linux / 锁屏服务） |
| [docs/ROADMAP.md](docs/ROADMAP.md) | 路线图 |
| [docs/TESTING.md](docs/TESTING.md) | 测试与验收记录 |
| [aurora-server/README.md](aurora-server/README.md) | 服务端模块说明 |
| [aurora-client/README.md](aurora-client/README.md) | 客户端模块说明 |

---

## 许可

项目计划采用非商业授权：允许个人学习、研究和非商业使用；商业使用、托管服务或再分发需获得单独书面许可。当前 Cargo 元数据仍是 `license = "MIT"`，且仓库没有 `LICENSE` 文件；正式发布前必须补齐授权文本并与本条说明保持一致。

---

<div align="center">
  <p>
    <a href="#readme-top">⬆️ 返回顶部</a> ·
    <a href="https://github.com/shuying-code/aurora-desk/releases">Releases</a> ·
    <a href="https://github.com/shuying-code/aurora-desk/issues">Issues</a> ·
    <a href="https://github.com/shuying-code">更多开源项目 (@shuying-code)</a>
  </p>
</div>
