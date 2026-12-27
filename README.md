# Aurora Desk

> **架构重构说明**：仓库已按 Java 三层架构精简重组为 **3 个模块**（并完成全部 Rust 源码注释中文化）：
>
> | 模块 | 路径 | 职责 | 产物 |
> | --- | --- | --- | --- |
> | **公共基础包** | `aurora-common/` | 线协议、加密握手、P2P 打洞与 QUIC 传输（原 `aurora-proto` + `aurora-p2p`） | 库依赖 |
> | **服务端** | `aurora-server/` | WebSocket 中继、P2P 会合信令、管理台与内嵌 WASM 浏览器端（`aurora-server/web-core/`） | `aurora-server` |
> | **客户端** | `aurora-client/` | 控制端 GUI、被控端 Host、视频编解码、文件/剪贴板同步与双栈网络层 | `aurora-client`、`aurora-smoke` |
>
> 详见各模块 `README.md`：`aurora-common/README.md`、`aurora-server/README.md`、`aurora-client/README.md`。

Aurora Desk 是一个 Rust 远程桌面项目，目标形态是单个桌面应用同时提供「连接远程」「允许被控」「设置」三个入口。`0.1.0` 已在 Windows 本机跑通一条真实核心闭环：中继配对、被控端屏幕采集、JPEG 帧传输、主控端显示、键鼠回注和错误密码拒绝均有对应实现或可复现验证。服务端由 `aurora-server`（WebSocket 中继 + 同源 Web 控制台 + 浏览器客户端 + 内置 P2P rendezvous，默认启用，无需独立进程）组成；屏幕数据面支持 P2P 直连优先，失败自动回退中继。

这不是生产版，也不是“完整支持 Windows/macOS/Linux”。当前真实实机验证只在 Windows 完成；macOS 和 Linux 只保留了跨平台代码路径，尚未验收。

## 现在能做到什么

- 单应用四页：`连接远程`、`允许被控`、`设置`、`帮助`；`允许被控`页已接 `HostSession`，可直接启动真实采集与共享；`帮助`页内嵌用户操作手册与服务端部署文档，离线可用。
- 「星雾玻璃」界面已落地：深空星雾背景、半透明玻璃卡片、线性图标、雷达状态与远端会话 HUD；设置页可切换 `星雾 / 云母 / 纯色` 三档材质，Windows 11 的「云母」档通过 DWM Mica 生效。
- 被控端使用 `xcap` 采集真实显示器；Windows 10/11 使用持续运行的 Windows Graphics Capture（WGC）会话，避免每帧重建抓屏会话，持续录制失败时回退单次抓屏。画面缩放后编码为 JPEG，经 `FrameChunk` 分片发送；64×64 瓦片变化检测只把变化瓦片的外接矩形编码成 `FrameRect` 局部更新，静止画面零视频流量。
- 向日葵式交互管线：键鼠注入成功后立即触发采集（8 ms 节流），主控端与浏览器客户端把局部补丁合成进保留画布、只上传补丁区域。视频帧从采集到写完整帧只允许一帧在途，慢链路会反向节流采集而不是丢弃补丁；每 300 个局部帧或 P2P 路径切换/关键帧请求时整帧重同步。
- 中继使用 WebSocket `/ws`，只转发 Noise 密文；有房间配对、1 host + 1 controller 限制、房间寿命/空闲清理、消息大小上限和连接级令牌桶限流。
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
- 文本剪贴板双向同步已接入（默认关闭，12 KiB 上限，独立阻塞线程）；图片剪贴板同步已实现（PNG、4096×4096 像素/4 MiB 上限，默认关闭）；文件剪贴板未实现。
- 桌面客户端带系统托盘（显示/隐藏、开始/停止共享、重新生成会话码、彻底退出）与登录自启（`--hidden` 静默进入托盘）；`aurora-client host --record <DIR>` 可本地录屏（MJPEG + JSONL 索引）。
- 密码失败在线锁定：host 按房间统计错误密码握手（10 分钟窗口 5/10/20 → 锁定 1/5/30 分钟），`AURORA_HOST_LOCKOUT=off` 可关闭。
- 文件传输（桌面客户端）：controller 可上传本机文件到 host 的接收目录；host 以 `--share-dir` 启动后可把顶层文件提供给 controller 下载。文件内容走当前 Noise 会话加密，单文件 4 GiB、分片 60 KiB；双方单遍流式读取、传输完成后用 `FileDigest` 校验 SHA-256，不再在会话建立或选择文件时预哈希；接收端使用临时文件与原子改名，默认保留 512 MiB 磁盘空间，host 接收目录默认执行 16 GiB 配额；默认关闭。

## 服务端组成

Aurora Desk 现在有可运行的“向日葵式核心服务端”，但不是完整云控制台：

| 服务 | 入口 | 作用 | 状态 |
| --- | --- | --- | --- |
| `aurora-relay` | `ws://.../ws`、`/health`、`/`、`/admin`、`/app`、`/api/status`、`/api/admin/*`、`/assets/*` | 房间配对、1 host + 1 controller、Noise 密文转发、限流与清理；管理员登录、在线客户端列表、浏览器远控入口与公共状态接口 | 已实现并实测 |
| `aurora-p2p-server` | UDP `0.0.0.0:8766` | 交换双方公网 UDP endpoint、基础 STUN Binding、辅助 NAT 打洞；打洞后可承载 QUIC + Noise 屏幕数据面 | 已实现；同机 1600×900 P2P 数据面实测，跨公网 NAT 待验收 |
| relay 内嵌 P2P | `AURORA_P2P_BIND` | 一个进程同时提供 WebSocket relay 与 UDP rendezvous | 已实现，`/health` 返回 `p2p` 状态 |

不包含：多用户账号与权限体系、持久化设备目录、连接审批后台、TURN 中继、多租户云管理、安装包分发。当前只有一个由环境变量配置的管理员账号，在线成员来自 relay 房间实时快照，不是持久设备管理后台。详细边界见 [ARCHITECTURE.md](docs/ARCHITECTURE.md) 与 [ROADMAP.md](docs/ROADMAP.md)。

## 服务端控制台与浏览器客户端

relay 进程内置同源 Web 资源，不依赖外部 CDN 或外部服务，离线环境可直接使用：

| 路径 | 用途 |
| --- | --- |
| `http://<relay>/` 或 `http://<relay>/admin` | 管理员登录与在线客户端控制台；登录后 3 秒轮询受保护快照，也可输入会话码/密码打开浏览器远控 |
| `http://<relay>/app` | 浏览器 controller：可独立输入 relay、会话码、密码，也可接收管理员页面的一次性凭据交接 |
| `http://<relay>/api/admin/session` | 查询管理员登录是否启用与当前 Cookie 会话状态 |
| `http://<relay>/api/admin/overview` | 需管理员认证；返回在线会话/成员元数据与运行状态 |
| `http://<relay>/api/status` | 公共聚合 JSON 状态接口，不含会话码或成员详情 |
| `http://<relay>/health` | 存活与可选 P2P 状态 |
| `http://<relay>/api/info` | 原根 JSON（服务名/协议版本） |

管理员登录后可看到服务名、版本、协议版本、运行时长、房间数/上限、活跃 host/controller、P2P 统计与最近活动，以及每个房间的 host/controller 角色、完整会话码、来源 IP 和连接时长。relay 仍无法看到密码、PSK、密钥、设备名、画面或输入。所有动态文本使用 `textContent`，不使用 `innerHTML`；登录尝试按来源 IP 限制为 5 分钟 8 次，会话 Cookie 为 `HttpOnly + SameSite=Strict`，HTTPS 反向代理下自动加 `Secure`。

管理员控制台使用两个独立秘密：

- `AURORA_ADMIN_USERNAME`：管理员账号，默认 `admin`。
- `AURORA_ADMIN_PASSWORD`：管理员密码，至少 12、最多 128 个字符；未设置时管理员登录禁用。
- 被控端密码由 host 生成/指定，与管理员密码不是同一个值。管理员选择会话后仍必须输入被控端密码，relay 不会保存或转发明文密码。

浏览器客户端在自身页面内完成 `Noise_XXpsk3_25519_ChaChaPoly_BLAKE2s` 握手与传输加解密，密码经 Argon2id 派生 PSK 后只留在浏览器内存；relay 仍只转发 Noise 密文，无法解密画面或输入。WASM 核心可离线重建：

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\build-web-core.ps1
```

当前浏览器客户端限制：

- 只支持 relay 数据面，浏览器 P2P 未实现；桌面客户端才支持 UDP P2P。
- 更新 host 与 relay 后，同一会话码最多接入 4 个客户端。主席位可控制键鼠，其余 3 个席位可观看和调节各自的画质。每条连接独立握手，输入、剪贴板、文件传输和 P2P 只开放给主席位。
- 浏览器版本不提供剪贴板、文件传输和显示器选择；默认使用首个显示器。
- 已在 Windows 上实测 Chromium（Edge）与 Firefox 的控制台和浏览器客户端；Firefox 客户端也收到真实 `1600×900` JPEG 帧。Safari 未实机验收，不作兼容性承诺。

## 状态分层

### 已实现并自动测试

| 范围 | 说明 |
| --- | --- |
| `aurora-proto` 协议与密码学 | 31 个测试，覆盖会话码/密码、Argon2id、Noise 握手、错误密码失败（responder 侧 `AuthFailed` 分类）、P2P session id、FrameGate 代际去重、整帧与 `FrameRect` 局部帧重组、矩形边界校验、剪贴板图片分片重组/越界/乱序/超时、图片分片切分、路径净化、文件分片线宽、`FileDigest` 往返等 |
| `aurora-file` 文件传输状态机 | 11 个测试，覆盖路径穿越/保留名拒绝、临时文件原子改名、长度与 SHA-256 校验、延迟摘要校验、目录配额/剩余空间拒绝、乱序/超限分片拒绝、哈希失败清理、发送分片边界与共享目录过滤 |
| relay 房间、转发与 Web 服务 | 25 个测试，包含真实 WebSocket 生命周期、加入/满房、密文 payload 转发、持续视频分片不被限流、按房间/按来源 IP 加入尝试限流、单 IP 活跃房间与建房配额、默认回环绑定与非回环告警、可选 P2P 健康状态、同源 HTML/CSS/JS/WASM/PWA 资源、`/api/status` 不泄漏秘密、管理员登录/登出与限流、受保护在线客户端快照、Secure Cookie、12 个并发状态请求 |
| `aurora-p2p` rendezvous、STUN、打洞与 QUIC 数据面 | 19 个测试，覆盖探测帧编解码、房间配对、nonce 换代、房间过期、房间上限、按 IP 限流（含畸形包消耗令牌）、畸形/超长 UDP 包拒绝、STUN Binding（IPv4/IPv6）、UDP punch 双向收包与 Windows UDP 错误处理、打洞后 QUIC + Noise 往返、错误 session id 拒绝、60 KiB 多 datagram 分片 |
| `aurora-clipboard` 文本+图片剪贴板桥接 | 4 个测试，覆盖空文本、超限文本与 12 KiB 边界、PNG 无损往返、超大图片降采样到 4 MiB 内、畸形图片双向拒绝 |
| host 采集/编码/输入映射/CLI/录屏/锁定 | 47 个测试，包含 64×64 瓦片脏矩形检测与阈值判定、SIMD 投递分辨率缩放、局部帧分片元数据、负显示器偏移、DPI 逻辑坐标映射、JPEG 下采样、整帧分片时间戳一致、按键日志脱敏、密码掩码、密码来源互斥、P2P ACK 超时，以及录屏整帧/局部补丁合成、越界补丁拒绝、画布重置、H.264 跳过、密码失败锁定策略（阈值/升级/滑窗/禁用） |
| client 设置/输入/传输/本地浏览器工作台 | 39 个测试，覆盖整帧/局部帧分类与画布重建、zune-jpeg 快速解码对等校验、设置钳制、按键映射、可打印快捷键、AltGr、重连帧序号、心跳超时判定、P2P 失败/超时回退、双路径去重、剪贴板旧配置迁移、relay URL、Welcome 版本/会话码校验、本地浏览器令牌注入、后台命令序列化与鼠标命令校验 |
| `aurora-video` FFmpeg H.264 编解码 | 14 个测试（13 通过 + 1 忽略），覆盖 ffmpeg 发现规则、加速器探测、参数模板与帧超时 |
| `aurora-web-core` 浏览器 WASM 加密核心 | 3 个测试，覆盖 Rust/WASM 固定向量、Noise 握手与 Hello/Welcome/多分片 JPEG/鼠标控制互通、原生 RNG 桥接 |
| workspace 质量门 | `cargo check --workspace --offline`、`cargo test --workspace --offline`（206 通过）、`cargo fmt --all -- --check` 均通过 |

### 已在 Windows 本机真实回环验证

- relay 监听 `127.0.0.1:18765`，host 采集到 `id=65537`、`3840×2160`、`scale_factor=1.5` 的显示器。
- 控制端收到真实 `1280×720` JPEG 帧；基础回环为 `45215` 字节，relay 重启验收中为 `127051` 字节，保存的远端帧 PNG 均为 `1280×720`。
- 局部帧真机验收（`2026-12-07`）：release relay + host + `aurora-smoke --hold 6` 回环，起手全帧 `116687` 字节；hold 阶段 6 秒内收到 36 个 `FrameRect` 局部帧（补丁多为 `128×128`~`512×384`，集中在光标活动区）；输入屏障 0-3 ms，鼠标移动与 Ctrl+C 注入全部为真。
- 输入往返屏障延迟记录为 `3 ms / 2 ms / 5 ms / 0 ms / 1 ms / 1 ms`。
- 鼠标真实移动 `(1340,948) -> (410,316)`，`moved=true`；`ShiftLeft` 按下 `key_injected=true`，抬起 `key_released=true`。
- 可打印组合键真实生效：`Ctrl+C` 的 `ctrl_c_down=true`、`ctrl_c_released=true`。
- host 日志确认 pointer、mouse button、key Down/Up 均已注入，且只记录 `kind` 与字符数，不写按键文本。
- GUI 已真实启动并截图；截图密码用 `AURORA_MASK_SECRETS=1` 遮罩。截图是连接页/被控页，真实远端帧由 smoke 单独保存。
- relay 重启重连实测：首帧 seq=1 后杀掉 relay 并重启，controller 记录 `reconnect attempt=1/2`，重新 Noise 握手成功，host 与 controller 均自动恢复，第二会话收到 `1280×720`、JPEG `127051` 字节的新帧（新会话 seq 重新从 1 开始）。
- P2P 数据面本机实测：独立 `aurora-p2p-server` + relay + host + smoke 三进程，输出 `1600×900` 帧、JPEG `174303` 字节（至少 3 个 60 KiB 分片），`frame via_p2p=true`，client UDP 计数 `sent=94 / received=909`，host `p2p_udp_datagrams_sent=784 / received=84`。
- 服务端控制台真实浏览器实测：Chromium/Edge 与 Firefox 161.0.1 均打开 `/admin`，确认服务名 `aurora-desk-relay`、协议版本正确、uptime 自动刷新、P2P 面板存在、无房间码泄漏、无 console error；两个独立 Edge 实例同时打开时均可显示 `2 / 2` host/controller。Firefox 161.0.1 的 `/app` 客户端也完成 WASM 自检并收到 `1600×900`、JPEG `169377` 字节真实帧。
- 浏览器客户端真实三端实测：relay + host + Edge `/app`，收到 `1600×900`、JPEG `169403` 字节真实帧；鼠标移动改变系统光标，左键 down/up 与 Shift down/up 被 `GetAsyncKeyState` 确认真实注入；页面打开后静置 35 秒仍保持连接且帧数持续增长，无 console error。
- 管理员远控实测（`2026-12-06`）：relay 设置管理员账号后，浏览器登录 `/admin` 看到 `K7P-9RX-M4N` 与 host 在线；点击「接管此会话」自动填入会话码，输入 host 配对密码后当前标签页打开 `/app`，WASM 完成 Noise 握手并显示 `1600×900`、JPEG `156395` 字节真实帧；`/api/admin/overview` 随后为 `hosts=1, controllers=1, can_control=false`，证明第二控制端已被拒绝。
- 文件传输双向实测：relay + host（`--receive-dir` + `--share-dir`）+ `aurora-smoke --upload ... --download ...`，800033 字节上传与 500035 字节下载均完成；两端 SHA-256 与源文件一致，接收目录无 `.aurora-part-*` 临时文件残留。
- 文件传输单遍摘要实测（`2026-12-05`）：协议 v3 的 `FileOffer.sha256` 显示 `pending`，上传 800033 字节、下载 500035 字节完成后由 `FileDigest` 校验 SHA-256，均与磁盘文件一致；接收目录临时文件残留为 0，整轮 smoke 耗时约 2.9 秒。
- 浏览器 `/app` 协议 v3 自检（`2026-12-05`）：Headless Edge 加载同源 WASM，`AuroraCore.selfTest()` 返回 `ok=true`、固定向量哈希 `f63f7294...e1dc92`；relay `/api/status` 返回 `protocol=3`。
- 本地浏览器工作台（`2026-12-06`）：临时端口直接打开 `http://127.0.0.1:17965/` 能自动注入当前令牌并读取快照；隐藏/召唤命令使 `window_visible` 在 `false/true` 间切换；实际发送 `Ctrl+Alt+Shift+A` 可召唤与隐藏；隐藏后保留最小化刷新循环并从任务栏/Alt-Tab 移除，浏览器命令仍可立即唤回；发送窗口关闭请求后进程存活并隐藏到后台；浏览器「彻底退出」后进程退出且监听端口关闭。全程未生成截图。同日复验 `--hidden` 启动：窗口创建即最小化停放在屏幕外且无任务栏按钮，浏览器直连、`show_window` 召唤、快捷键往返切换、`WM_CLOSE` 只隐藏不退出、浏览器「彻底退出」结束进程并释放端口，14 项检查全部通过，同样全程无截图。

### 已实现但仅代码/单测，未跨平台实机

- macOS 和 Linux 的 `xcap`/`enigo` 路径；未做 macOS/Linux 实机验证，不能写成“已支持”。
- 多显示器选择逻辑已接通：`QualityUpdate.monitor_id` 会切换采集目标；本机只有 1 台显示器，未做多屏实机验收。
- 客户端 `wss://` + rustls 证书校验路径；relay 自身没有 TLS 终止，公网必须放在 TLS 反向代理后。
- 文本剪贴板同步：代码、单测与编译通过；同机回环共享系统剪贴板，跨机双端同步尚未实机验收。
- 图片剪贴板同步、host 本地录屏、密码失败锁定、系统托盘与开机自启：代码、单测与编译通过；图片跨机双端、托盘/自启的 macOS/Linux 路径待实机验收。
- 按来源 IP 的建房/加入限流已实现并自动测试；但 relay 看不到 Noise 握手结果，不能做“密码失败专用”计数。
- UDP rendezvous + 打洞协议：同机回环用真实进程验证双向 `punch_ok`；尚未做跨公网 NAT 实测，也没有 TURN 中继回退。
- P2P 数据面：屏幕流已能走打洞后的 QUIC over UDP，并在失败/超时时回退 relay；跨公网真实 NAT、弱网、网络切换与 TURN 未验收。

### 未实现

- 音频传输、文件剪贴板、权限审批后台、逐次来源提示。
- 用户账号、设备目录、设备在线状态、连接同意/权限审批后台。
- TURN/中继回退、跨公网 NAT 穿透验收（基础 STUN Binding 已兼容，不等于完整 STUN/TURN 服务）。
- P2P 的跨公网真实 NAT/弱网验收；本机回环不能代表公网直连成功，对称 NAT 没有 TURN 时只能回退 relay。
- relay 侧按来源 IP 的密码失败计数（relay 看不见握手结果）；host 侧已实现按房间的密码失败锁定。
- macOS 权限被拒后的一键跳转与状态面板；Linux Wayland portal 适配。
- 安装包、代码签名、公证、自动更新。

## 最近验证

核对日期：`2026-12-09`，Windows 11 `10.0.26200`，Rust `1.97.1`。

```text
cargo check --workspace --offline
  -> 通过；仅本机 LNK4044 链接器选项警告，0 个项目代码警告

cargo test --workspace --offline
  -> 全部通过：proto 31、file 11、net 14、relay 25、p2p 19、clipboard 4、host 47（lib 42 + main 5，另有 1 个手动基准忽略）、client 39、video 13（+1 忽略）、web-core 3（共 206 通过）

cargo fmt --all -- --check
  -> 通过

cargo build --workspace --release --offline
  -> 通过
```

打包复验（`2026-12-09`）：三端产物从当前 HEAD 全量重建——Windows x64 服务端 / 客户端两个 zip（`build-all-split.ps1 -Offline`，包内 relay 自检 `/health`、`/api/status`、`/app`、`aurora_core.wasm`、PWA manifest 全部 200，内嵌 P2P rendezvous 启停正常）、Android arm64 / armeabi-v7a 两个 APK（`build-android.ps1 -Abi all`，apksigner 校验签名通过）与 Web PWA `aurora-web-mobile.zip`；顺带修复 `-Offline` 参数在 Windows PowerShell 5.1 下被展开成单字符的缺陷，并为含中文注释的打包脚本补充 UTF-8 BOM。

UDP rendezvous 本机验收（`2026-12-04`）：独立 `aurora-p2p-server` + 两个真实 `aurora-p2p-probe` 进程连续 3 轮双端 `punch_ok`；relay 设置 `AURORA_P2P_BIND` 后 `/health` 的 `p2p.rooms/probes` 正常增长。该结果只覆盖同机 UDP 回环，不代表真实 NAT 穿透。

P2P 屏幕数据面三进程 smoke（`2026-12-04`）：独立 `aurora-p2p-server` + relay + host + `aurora-smoke --require-p2p`，真实输出 `1600×900` 帧、JPEG `174303` 字节、`frame via_p2p=true`，client UDP 计数 `sent=94 / received=909`，host `p2p_udp_datagrams_sent=784 / received=84`。证据见下方文件。

浏览器与多客户端验收（`2026-12-04`）：Edge `/app` 收到 `1600×900`、JPEG `169403` 字节帧；Firefox `/app` 收到 `169377` 字节帧；`aurora-web-core` WASM 固定向量哈希与 Rust 侧一致（`f63f7294...e1dc92`）；两个独立 admin 浏览器实例同时打开并刷新；两个 host + 桌面/浏览器两个 controller 并行成功，`/api/status` 记录 `rooms=2, hosts=2, controllers=2`。

文件传输单遍摘要与浏览器 v3 自检（`2026-12-05`）：协议 v2→v3 新增双向 `FileDigest`；`FileOffer.sha256=pending` 表示摘要随后补发。真实 relay+host+smoke 完成 800033/500035 字节双向传输，SHA-256 全部一致且无临时文件残留；Headless Edge `/app` 自检 `ok=true`，固定向量哈希与 Rust 一致，`/api/status` 为 `protocol=3`。WASM 重建大小 409332 字节，SHA-256 `1B74489F090E...34DF87`（见 `docs/TESTING.md` 3.12、3.13）。

真实回环证据（`2026-12-04` 本轮）：

```text
E:\Codex\2026-12-04\curl-https-api-moark-com-v1-2\outputs\aurora-smoke-evidence-2026-12-04.txt
E:\Codex\2026-12-04\curl-https-api-moark-com-v1-2\outputs\aurora-smoke-frame-2026-12-04.png
E:\Codex\2026-12-04\curl-https-api-moark-com-v1-2\outputs\aurora-reconnect-evidence-2026-12-04.txt
E:\Codex\2026-12-04\curl-https-api-moark-com-v1-2\outputs\aurora-reconnect-frame-2026-12-04.png
E:\Codex\2026-12-04\curl-https-api-moark-com-v1-2\outputs\aurora-p2p-evidence-2026-12-04.txt
E:\Codex\2026-12-04\curl-https-api-moark-com-v1-2\outputs\aurora-p2p-data-smoke-2026-12-04.txt
E:\Codex\2026-12-04\curl-https-api-moark-com-v1-2\outputs\aurora-p2p-data-frame-2026-12-04.png
E:\Codex\2026-12-04\curl-https-api-moark-com-v1-2\outputs\aurora-admin-chromium-2026-12-04.png
E:\Codex\2026-12-04\curl-https-api-moark-com-v1-2\outputs\aurora-admin-firefox-2026-12-04.png
E:\Codex\2026-12-04\curl-https-api-moark-com-v1-2\outputs\aurora-browser-client-frame-2026-12-04.png
E:\Codex\2026-12-04\curl-https-api-moark-com-v1-2\outputs\aurora-browser-client-firefox-2026-12-04.png
E:\Codex\2026-12-04\curl-https-api-moark-com-v1-2\outputs\aurora-multi-client-evidence-2026-12-04.json
E:\Codex\2026-12-04\curl-https-api-moark-com-v1-2\outputs\aurora-admin-instance1-2026-12-04.png
E:\Codex\2026-12-04\curl-https-api-moark-com-v1-2\outputs\aurora-admin-instance2-2026-12-04.png
E:\Codex\2026-12-04\curl-https-api-moark-com-v1-2\outputs\aurora-file-smoke-2026-12-05.log
E:\Codex\2026-12-04\curl-https-api-moark-com-v1-2\outputs\aurora-file-transfer-evidence-2026-12-05.txt
```

上一轮源码快照（无 `.git`）由 `coord.py snapshot` 生成，哈希写入 `s1-final-6/evidence.txt` 与 QA 交接单；本轮改动后需重新生成快照。

## 架构

```mermaid
flowchart LR
    C["Controller GUI<br/>连接远程"] -->|"WebSocket + JSON<br/>Create / Join / Payload"| R["Aurora Relay<br/>只转发密文"]
    H["Host<br/>xcap 采集 + enigo 注入"] -->|"WebSocket + JSON<br/>Create / Join / Payload"| R
    C <-->|"Noise XXpsk3<br/>端到端加密"| H
    C <==>|"QUIC over punched UDP<br/>+ Noise 加密（P2P 优先）"| H
    C -.->|"UDP rendezvous / punch"| P["aurora-p2p-server"]
    H -.->|"UDP rendezvous / punch"| P
```

relay 负责房间配对和密文转发，不参与 Noise 握手。controller 与 host 在 relay 之上完成 Noise 握手，之后每个 `payload` 是一条完整的 Noise transport message。双方配置 P2P 后，打洞成功时屏幕帧走 QUIC over UDP，每条应用消息仍在 QUIC 之上经 Noise transport 加密；控制消息始终走 relay。P2P 失败或超时自动回退 relay，详细契约见 [PROTOCOL.md](docs/PROTOCOL.md)。

运行顺序：

1. host 生成会话码和独立密码，向 relay 注册房间。
2. 用户通过可信渠道把会话码和密码交给控制方。
3. controller 加入同一房间，作为 Noise initiator 发起握手。
4. host 采集屏幕，按 `FrameChunk` 分片发送 JPEG；controller 重组、解码并显示。
5. controller 发送 `ControlMessage`；host 校验并注入。

## 快速开始

### 前置条件

- Windows 10/11 桌面会话；当前实机为 Windows 11 `10.0.26200`。
- Rust 清单最低版本为 `1.89`；本次验证使用 `rustc 1.97.1`。
- Windows GUI 默认使用 `wgpu` 的 D3D12 后端，避免旧 AMD OpenGL 驱动（`atio6axx.dll`）闪退；如遇兼容问题，可设置 `AURORA_RENDERER=glow` 临时回退到 OpenGL。
- relay 默认监听 `0.0.0.0:8765`，局域网内客户端只需填写服务端 IP；经 TLS 反向代理暴露到公网时，把 `AURORA_BIND` 改为 `127.0.0.1:8765` 并使用 `wss://`。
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
cargo build --workspace --release --offline
```

### 本机 UDP rendezvous / 打洞验收

独立启动 P2P 服务端（默认 `0.0.0.0:8766`；本机验收建议绑回环）：

```powershell
$env:AURORA_P2P_BIND = '127.0.0.1:18766'
$env:AURORA_P2P_MAX_ROOMS = '8'
cargo run -p aurora-p2p --bin aurora-p2p-server --release --offline
```

另开两个终端，用同一会话码分别模拟 host 与 controller：

```powershell
cargo run -p aurora-p2p --bin aurora-p2p-probe --release --offline -- `
  --server 127.0.0.1:18766 --code 123456789 --role host --timeout 10

cargo run -p aurora-p2p --bin aurora-p2p-probe --release --offline -- `
  --server 127.0.0.1:18766 --code 123456789 --role controller --timeout 10
```

两端都应打印 `local=... observed=... peer=...` 和 `punch_ok source=...`。这只证明 rendezvous 与 UDP 打洞探测可用，不代表屏幕流已经走 P2P。relay 也可以同进程启动该服务：设置 `AURORA_P2P_BIND=0.0.0.0:8766` 后，`/health` 的 `p2p` 字段会显示房间与探测计数。

### 本机 relay + host + smoke 回环

终端 1，启动 relay。relay 读取 `AURORA_BIND`、`AURORA_MAX_ROOMS`、`AURORA_TRUST_PROXY`、`AURORA_ADMIN_USERNAME`、`AURORA_ADMIN_PASSWORD`，没有 `--bind` 参数：

```powershell
$env:CARGO_TARGET_DIR = 'E:\Codex\2026-11-28\f-codex\work\aurora-build'
$env:AURORA_BIND = '127.0.0.1:18765'
$env:AURORA_MAX_ROOMS = '32'
$env:AURORA_ADMIN_USERNAME = 'admin'
$env:AURORA_ADMIN_PASSWORD = '<至少 12 位的管理员密码；不要与 host 配对密码相同>'
# 仅当 relay 只接受可信反向代理访问时再设置；用于按真实客户端 IP 限流
# $env:AURORA_TRUST_PROXY = '1'
cargo run -p aurora-relay --offline
```

随后打开 `http://127.0.0.1:18765/admin`，输入管理员账号和密码。host 上线后页面会显示完整会话码和角色；点击「接管此会话」或手动填写会话码，再输入 host 的配对密码，即可在当前标签页打开 `/app` 远控。管理员密码通过环境变量注入，不要提交到仓库、写入日志或放进公开截图。HTTPS 反向代理部署还需设置 `X-Forwarded-Proto`，否则管理员 Cookie 不会带 `Secure`。

终端 2，启动 host。默认只打印会话码和掩码密码；本机需要完整密码配对时，显式加 `--show-password`，且不要把该输出贴到公开日志或截图。密码推荐用 `--password-stdin`（从 stdin 读一行）或 `--password-file <仅本人可读的文件>` 传入；`--password <值>` 会出现在进程命令行，不建议使用，程序会在 stderr 警告：

```powershell
$env:CARGO_TARGET_DIR = 'E:\Codex\2026-11-28\f-codex\work\aurora-build'
'<配对密码>' | cargo run -p aurora-host --offline -- --relay ws://127.0.0.1:18765 --password-stdin --fps 30
```

GUI 默认开启剪贴板同步（可在「共享选项」中逐项关闭）；headless host 需要时加 `--clipboard`。单条文本上限 12 KiB；图片为双向 PNG，解码上限 4096×4096、编码后上限 4 MiB。文件剪贴板未实现。

本地录屏：host 加 `--record <DIR>`，会把实际投递的 JPEG 画面（整帧 + 局部帧在保留画布上合成）写成 `00000001.jpg …` 序列、`frames.jsonl` 时间戳索引与 `recording.json` 摘要；H.264 会话跳过录制。桌面客户端在「设置」里可打开系统托盘与开机自启（登录后 `--hidden` 进入托盘）。

GUI 默认开启文件传输（可在「共享选项」中关闭）；headless host 用 `--receive-dir <目录>` 接收 controller 上传，用 `--share-dir <目录>` 把该目录顶层普通文件提供给 controller 下载（跳过符号链接，单文件上限 4 GiB）。`--receive-quota-gb` 默认 16，限制接收目录总量；`0` 表示不设总量上限，但仍会保留 512 MiB 磁盘空间。GUI 在「设置」中勾选「允许与被控端互传文件」并填写接收/共享目录与接收配额；远程会话底栏打开「文件传输」窗口。浏览器 `/app` 不支持文件传输。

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

`aurora-smoke` 会保存真实帧 PNG，验证鼠标移动和 `ShiftLeft` 注入；失败时以非零状态退出。它支持 `--relay`、`--code`、`--password`、`--output`、`--timeout`，也支持 `--p2p IP:PORT --require-p2p` 验证 P2P 数据面；`--upload <文件>` 验证上传、`--download <文件名> --download-dir <目录>` 验证下载并校验 SHA-256。环境变量包括 `AURORA_RELAY`、`AURORA_CODE`、`AURORA_PASSWORD`、`AURORA_P2P`、`AURORA_REQUIRE_P2P`、`AURORA_SMOKE_OUTPUT`、`AURORA_DOWNLOAD_DIR`。

### GUI

```powershell
$env:CARGO_TARGET_DIR = 'E:\Codex\2026-11-28\f-codex\work\aurora-build'
cargo run -p aurora-client --offline
```

GUI 是单应用四页：`连接远程`、`允许被控`、`设置`、`帮助`。首次启动会要求填写中继服务器 IP：只填 IP（或域名），客户端自动补 `ws://`、默认端口 `8765` 和 `/ws`，连接成功后才进入主界面。`允许被控`页的「启动被控」会启动真实 `HostSession`，不是只生成占位卡片。截图时可用：

```powershell
$env:AURORA_START_PAGE = 'share'   # connect | share | settings
$env:AURORA_MASK_SECRETS = '1'     # 只用于截图遮罩密码
cargo run -p aurora-client --offline
```

启动后默认同时开启本地浏览器工作台。在「设置 → 后台与窗口」可配置后台行为、浏览器端口和全局快捷键；浏览器直接打开 `http://127.0.0.1:17865/`（端口被修改时用新端口）即可使用。关闭原生窗口或关闭浏览器标签页都不会结束后台进程；客户端里的「彻底退出 Aurora Desk」和浏览器中的「彻底退出」是仅有的正常退出入口。用 `aurora-client --hidden` 启动时原生窗口从不出现，进程作为纯后台运行，浏览器照常可用，全局快捷键或浏览器里的「召唤客户端」仍可唤出原生窗口。

Windows 下 `aurora-client.exe` 按 GUI 子系统链接，双击启动不会再带出控制台黑窗口；日志写到 `%APPDATA%\AuroraDesk\logs\aurora-client.log`，可用 `--log-dir <目录>` / `--log-file <文件>` 或环境变量 `AURORA_LOG_DIR` / `AURORA_LOG_FILE` 改到指定位置。从终端启动 `host` / `probe` 子命令时进程会自动挂回父控制台，会话码与错误提示照常可见。

被控/主控两步完整操作、设置项逐项说明、文件传输、剪贴板、托盘与 headless host 用法见 [用户操作手册](docs/USER_GUIDE.md)。

## 功能矩阵

| 功能 | 状态 | 说明 |
| --- | --- | --- |
| relay 房间配对与密文转发 | Windows 已实测 | `/ws`、`/health`、1 host + 1 controller、真实 WebSocket 测试 |
| 管理员 Web 控制台与浏览器接管 | Windows 已实测 | `/admin` 管理员登录、在线 host/controller 快照、会话码/IP/时长、`/api/admin/*` 受保护接口；可从页面直接进入 `/app` 完成真实 Noise 远控 |
| 浏览器 controller | Windows 已实测 | 同源 `/app`，WASM 内完成 Noise/Argon2id/bincode；收到真实 JPEG，键鼠真实注入；仅 relay 数据面 |
| 本地浏览器工作台与后台运行 | Windows 已实测 | 默认 `127.0.0.1:17865`；浏览器直连、召唤/隐藏客户端、全局快捷键、明确退出；关闭窗口只隐藏到后台 |
| IPv6/IPv4 自适应中继线路 | Windows 已实测 | 主控端和被控端并发探测中继域名的 IPv4/IPv6，按连通性和 WebSocket 延迟选线。延迟接近时沿用已选线路，首次优先 IPv6。开启断线重连后，主控端可在备用线路连续明显更快时自动重连切换；单一 IP 地址直接走对应协议。 |
| UDP rendezvous / NAT 打洞探测 | Windows 本机已实测 | 独立 `aurora-p2p-server` 或 relay 内嵌；真实双进程 `punch_ok`，跨公网 NAT 未验收 |
| P2P 屏幕数据面 | Windows 本机已实测 | 打洞后 QUIC + Noise 承载屏幕帧，失败/5 秒无数据自动回退 relay；跨公网 NAT/弱网未验收 |
| 被控端屏幕采集与 JPEG | Windows 已实测 | `xcap` 真实采集；采集在线程 + 有界 channel 中运行 |
| 主控端 GUI 查看 | Windows 已实测 | 真实帧解码、纹理更新、显示器切换、画质/帧率设置、全屏铺满 |
| 键鼠注入 | Windows 已实测 | `enigo` 真实移动与 Shift 按下/抬起 |
| 会话码 + 独立密码 | 已测试并实测 | 协议层 22 测试；真实闭环使用独立密码 |
| 断线重连 | Windows 已实测 | relay 重启后 host 最多 5 次、client 指数退避重连并重新 Noise 握手；认证后 30 秒心跳超时已接入 |
| 多显示器选择 | 部分验证 | `monitor_id` 切换逻辑已接通；只有 1 台显示器实机测过 |
| 多客户端并存 | 已实现 | 同一会话最多 1 个控制端与 3 个观看端，可混用原生与浏览器客户端 |
| 画质/帧率手动设置 | 已实现 | 手动参数可用；编码耗时或整帧写包耗时超过帧预算时按级别下调，压力解除后逐级回升 |
| 慢链路自适应流畅度 | 已实现 | 按实际完成一帧所有分片的写入耗时判断链路压力，不再用“帧大小 × 目标帧率”估算带宽；静态画面和稀疏局部补丁不会被误判为低带宽。编码耗时与写包耗时分别按帧预算触发降档，切换分辨率后的首帧不参与判定，恢复需要连续编码余量 |
| 在线密码失败锁定 | 已实现（host 侧） | relay 仍只有按房间/按 IP 加入限流；host 识别 `AuthFailed` 后按房间锁定：10 分钟窗口 5/10/20 次 → 1/5/30 分钟，可 `AURORA_HOST_LOCKOUT=off` 关闭 |
| tile/变化区域更新 | 已实现并实测 | 64×64 瓦片差分，脏矩形外接框超过画布 65% 时自动退化为整帧；局部补丁在控制端保留画布上合成、仅上传补丁区域；慢链路通过整帧在途许可反向节流，不丢弃单个分片或补丁 |
| 剪贴板文本 | 已实现，待双机验收 | 双向 UTF-8、默认开启、12 KiB 上限 |
| 剪贴板图片 | 已实现，待双机验收 | 双向 PNG、默认开启、4096×4096 像素与 4 MiB 上限、60 KiB 分片、独立阻塞线程 |
| 文件传输 | 桌面客户端已实现并实测 | 双向，单文件 4 GiB、分片 60 KiB；单遍流式读取，`FileDigest` 传后校验 SHA-256，临时文件原子改名；host 接收目录默认 16 GiB 配额，所有接收端保留 512 MiB 空间；默认开启；浏览器客户端不支持；仅走 relay 密文通道 |
| 音频、权限管理 | 未实现 | 见 [ROADMAP.md](docs/ROADMAP.md) |
| 录屏 | 已实现 | host `--record <DIR>` 本地 MJPEG 录屏 + `frames.jsonl` 索引 + `recording.json` 摘要（仅 JPEG 视频流） |
| 系统托盘 | 已实现 | 显示/隐藏窗口、开始/停止共享、重新生成会话码、彻底退出；设置页可关闭（默认开启） |
| 开机自启 | 已实现 | 设置页开关，登录后 `--hidden` 后台启动（Windows 注册表 / macOS LaunchAgent / Linux XDG autostart） |
| macOS/Linux | 未实机验证 | 只有代码路径，不能宣称已支持 |
| 安装包、签名、公证、自动更新 | 部分实现 | 多端产物矩阵与 CI 打包见 [PACKAGING.md](docs/PACKAGING.md)；代码签名/公证/自动更新仍未实现 |

## 安全要点

- 会话码只用于找到房间，本身不提供机密性，不能替代密码。
- 密码至少 12 个字符；自动生成 16 位混合字符，不用 6 位数字。
- controller 与 host 使用 `Noise_XXpsk3_25519_ChaChaPoly_BLAKE2s`；PSK 由密码和会话码经 Argon2id 派生。
- relay 只看到房间码、密文长度、时序和连接元数据，不能解密 `payload`。
- 浏览器客户端复用同一 `Noise_XXpsk3` 协议，在 WASM 内完成握手和传输加解密；密码与 PSK 不发送给 relay。WASM 由 relay 同源提供，因此被攻陷的 relay 可以篡改页面代码——这是 Web 部署边界，不能把“同源页面”当成比 relay 更可信。
- 管理员页面需要登录，公开 `/api/status` 仍只显示聚合计数；受保护 `/api/admin/overview` 会显示完整会话码与来源 IP，但永不显示密码、PSK、密钥、设备名或画面。动态文本全部通过 `textContent` 写入，避免 XSS。
- relay 当前限制：单房间 2 人、单条 WebSocket JSON 消息 256 KiB、单个二进制 payload 密文 65,535 字节、单房间 60 秒 10 次加入尝试、按来源 IP 60 秒 60 次加入尝试、单 IP 8 个活跃房间/10 分钟 20 次建房尝试、最多 512 个房间；房间寿命 12 小时、无 controller 时 10 分钟空闲清理。码流速率不设上限，出站队列满时小消息背压等待、过期视频帧直接丢弃。
- 反向代理后若要让 relay 按真实客户端 IP 限流，必须显式设置 `AURORA_TRUST_PROXY=1`，并只允许可信代理访问 relay；否则会使用 TCP 对端地址（代理 IP）。relay 看不到 Noise 握手结果，密码失败锁定由 host 侧按房间实施（`AURORA_HOST_LOCKOUT=off` 可关闭）。
- 公网必须使用 `wss://` 并校验证书；relay 自身不做 TLS 终止，需由 Caddy/Nginx 等反向代理终止 TLS。
- 日志不得记录密码、PSK、会话密钥、屏幕内容或剪贴板内容。host CLI 默认只打印掩码密码；`--show-password` 才会输出完整值，该输出同样不得贴到公开日志。
- 文件接收会拒绝路径穿越、保留设备名、NUL 与符号链接目标；先写临时文件、校验长度与 SHA-256 后原子改名。文件名和内容均只存在于 host/controller 本地与 Noise 密文中，不写入 relay 日志。

详见 [SECURITY.md](docs/SECURITY.md)。

## 平台支持

| 平台 | 采集 | 注入 | 当前验证状态 |
| --- | --- | --- | --- |
| Windows 10/11 | `xcap` | `enigo` | 唯一完成真实采集/注入/GUI 回环验证的平台 |
| macOS | 启动时请求「屏幕录制」授权 | 启动时请求「辅助功能」授权 | 未实机验证 |
| Linux X11 | 代码路径存在 | 代码路径存在 | 未实机验证 |
| Linux Wayland | 需 portal 适配 | 通常受限 | portal 未实现，未实机验证 |

Windows 上的任务管理器等管理员窗口由被控端在程序启动时集中请求一次 UAC
授权，运行期间不再弹窗（可在设置中关闭）。同一次授权还会把随客户端分发的
`aurora-secure-service.exe` 安装到 `%ProgramFiles%\Aurora Desk`，注册为
LocalSystem 自动启动服务，用于在 `Win+L` 锁屏、UAC 安全桌面等场景下采集
Winlogon 安全桌面并转发真实键鼠输入；被控端开启远程键鼠时，主控端可完整查看
画面并直接进行键鼠操作。受保护视频的采集仍取决于 Windows 版本与内容保护策略。服务需要管理员权限安装，
可用 `aurora-secure-service.exe --uninstall` 卸载。该锁屏路径需在目标
Windows 版本上完成真实 `Win+L` 验收，不能仅以同机回环截图替代。
坐标语义是“采集帧内归一化 0..1”，host 再映射到 DPI 缩放后的逻辑桌面坐标；
不要描述为物理像素。详见 [PLATFORM.md](docs/PLATFORM.md)。

## 打包产物

GitHub Actions `Release Build` 手工触发后产出：Windows x64 zip、macOS
universal tar.gz、Linux x64/arm64/armv7 tar.gz、Android APK（arm64-v8a +
armeabi-v7a，控制端）、Web PWA bundle（iOS Safari「添加到主屏幕」）与
`ghcr.io` 双架构 relay 镜像。各产物的用法、安装方式与签名现状见
[PACKAGING.md](docs/PACKAGING.md)。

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
│  ├─ DEPLOYMENT.md
│  ├─ USER_GUIDE.md
│  └─ TESTING.md
├─ scripts/
│  └─ build-web-core.ps1   # 离线重建浏览器 WASM 核心
└─ crates/
   ├─ aurora-proto/           # 协议、Noise、Argon2id、分片、路径净化
   ├─ aurora-file/            # 文件传输状态机、SHA-256、临时文件原子落盘
   ├─ aurora-relay/           # WebSocket 房间中继 + 同源控制台/浏览器客户端资源
   ├─ aurora-p2p/             # UDP rendezvous 服务端、打洞客户端与 probe
   ├─ aurora-clipboard/       # 文本 + 图片剪贴板桥接（独立阻塞线程）
   ├─ aurora-host/            # xcap 采集、JPEG、enigo、HostSession
   ├─ aurora-client/          # egui 单应用 GUI、controller session、aurora-smoke
   └─ aurora-web-core/        # 浏览器 WASM：Noise/Argon2id/bincode/帧重组
```

## 已知限制

- macOS/Linux 未实机验证；Wayland portal 未实现。
- 认证后 30 秒心跳超时已在 host 与 client 两侧接入；relay 重启后的完整重连已在 Windows 本机实测，跨公网/弱网重连仍待验收。
- `FrameAssembler` 已校验同一 `seq` 的元数据一致性，client 已每 2 秒驱动重组超时 `sweep`。
- 剪贴板文本/图片同步默认开启且待双机实机验收；文件剪贴板未实现。
- 文件传输只在同机 relay 回环做过双向实测；跨公网大文件、弱网、断点续传、同一会话并发多文件未验收；浏览器客户端不支持文件传输。
- 按来源 IP 的加入/建房尝试限流已接入；密码失败锁定在 host 侧按房间实施，relay 侧计数不可行。
- UDP rendezvous/打洞不保证所有 NAT 类型可直连；没有 TURN，对称 NAT 或企业防火墙下屏幕流会回退 relay。P2P 数据面已在本机跑通，但跨公网真实 NAT/弱网未验收。
- GUI 截图展示的是连接页和被控页，真实远端画面由 `aurora-smoke` 保存的 PNG 单独证明。

## 授权

项目计划采用非商业授权：允许个人学习、研究和非商业使用；商业使用、托管服务或再分发需获得单独书面许可。当前 Cargo 元数据仍是 `license = "MIT"`，且仓库没有 `LICENSE` 文件；正式发布前必须补齐授权文本并与本条说明保持一致。

## 文档

- [用户操作手册](docs/USER_GUIDE.md)
- [协议契约](docs/PROTOCOL.md)
- [安全模型](docs/SECURITY.md)
- [架构设计](docs/ARCHITECTURE.md)
- [部署与 TLS](docs/DEPLOYMENT.md)
- [路线图](docs/ROADMAP.md)
- [平台支持](docs/PLATFORM.md)
- [测试与验收](docs/TESTING.md)
