# Aurora Desk 协议契约

本文固定 Aurora Desk `0.1.0` 的线上协议。字段、长度和顺序以 `crates/aurora-proto/src/lib.rs` 为准；本文区分已经实现的行为与仍未补齐的边界检查。

协议版本：`7`。所有整数使用 little-endian 的 bincode 表示；relay 外层 JSON 不受此影响。版本 `2` → `3` 新增双向 `FileDigest` 并允许 `FileOffer.sha256` 使用全零待定哨兵；版本 `4` → `5` 把双向 `ClipboardImage` 重定义为分片 PNG 载荷，并让 responder 以 `AuthFailed` 区分“错误密码”与其他握手错误；版本 `5` → `6` 新增 `HostMessage::SecureDesktop`，用于报告 Windows Winlogon 安全桌面；版本 `6` → `7` 为该消息增加 `interactive`，表示 LocalSystem 安全桌面助手是否已接入并允许远程键鼠。

## 1. 连接与分层

```text
┌──────────────────────────────────────────────┐
│ WebSocket（本机 ws://，公网必须 wss://）      │
│ ┌──────────────────────────────────────────┐ │
│ │ relay JSON：create/join/payload/...      │ │
│ │ ┌──────────────────────────────────────┐ │ │
│ │ │ Noise transport message（密文）      │ │ │
│ │ │ ┌──────────────────────────────────┐ │ │ │
│ │ │ │ bincode Control/HostMessage      │ │ │ │
│ │ │ └──────────────────────────────────┘ │ │ │
│ │ └──────────────────────────────────────┘ │ │
│ └──────────────────────────────────────────┘ │
└──────────────────────────────────────────────┘
```

每个 WebSocket 文本消息承载一条完整的 relay JSON 消息。每个 `payload` 的 base64 解码结果承载一条完整的 Noise transport message，不对 Noise 消息做二次分片。应用层大对象（屏幕帧、文件块、剪贴板图片）在 Noise 明文内部使用自己的分片字段。

两端原生客户端在 Welcome 之后协商启用明文画面（`HostMessage::PlainVideoEnabled`）时，host→controller 的 `payload.data` 解码结果以 1 字节线路标记开头：`0x00` 后跟 Noise 密文（键鼠、剪贴板、文件等控制数据，以及所有 Winlogon 锁屏画面分片），或 `0x01` 后跟明文 `bincode HostMessage`（普通桌面的整个画面 / 补丁 / 光标元数据）。relay 仍然只把它当作不透明字节转发。锁屏/Winlogon 帧即使双方协商了明文画面，也强制走 `0x00` 密封路径且不进入 P2P 视频队列。浏览器客户端、未协商双方或 host 设置 `AURORA_SECURE_VIDEO=1` 时，仍是无标记的 Noise 密文。

当前 `MAX_WS_MESSAGE = 256 KiB`，`MAX_WIRE_PAYLOAD = 65,519` 字节（Noise 单条 65,535 字节上限减去 16 字节 AEAD 开销），relay 对单个二进制 `payload` 的密文上限为 `MAX_WIRE_PAYLOAD + 16 = 65,535` 字节。`SecureSession::seal` 已按 `MAX_WIRE_PAYLOAD` 执行明文上限检查。

## 2. Relay 外层 JSON

### 2.1 client -> relay

```json
{"type":"create","code":"123456789"}
{"type":"join","code":"123456789"}
{"type":"payload","data":"BASE64_NOISE_BYTES"}
{"type":"leave"}
{"type":"ping"}
```

| 消息 | 字段 | 约束 |
| --- | --- | --- |
| `create` | `code` | 规范化后的 9 位数字；host 注册房间 |
| `join` | `code` | 同一格式；controller 加入已有房间 |
| `payload` | `data` | 标准 Base64 字符串，解码后为一条完整 Noise 消息 |
| `leave` | 无 | 主动离开当前房间 |
| `ping` | 无 | 应用层保活，relay 回 `pong` |

### 2.2 relay -> client

```json
{"type":"created","code":"123456789","expires_in_secs":43200}
{"type":"joined","code":"123456789"}
{"type":"peer_joined"}
{"type":"peer_left"}
{"type":"payload","data":"BASE64_NOISE_BYTES"}
{"type":"error","error":"room_full"}
{"type":"error","error":{"protocol":"bad frame"}}
{"type":"pong"}
```

`RelayError` 无内部标签：单元变体序列化为字符串，`Protocol(String)` 序列化为 `{"protocol":"..."}`。错误必须放在独立的 `error` 字段，不能与 `RelayServerMessage` 共用 `type` 标签。该结构已由 `relay_error_frames_are_valid_json_without_duplicate_keys` 测试覆盖，断言每条消息只有一个 `type` 键并可往返解析。

旧房间规则：1 个 host + 1 个 controller。`create` 建立 host 房间；第二个 `create` 同一码必须冲突；`join` 必须在 host 已存在且 controller 位为空时成功。`leave` 或断线后释放对应席位；host 离开会移除房间并通知 controller，controller 离开会保留房间并通知 host。

新版 host 以 create_shared 注册房间，并使用随机 32 字节令牌和 attach_host 挂接最多 4 条独立通道。join 结构保持一致，按可用席位顺序配对。第 0 席位可控制，其余席位只读。每个席位单独协商 Noise 密钥，退出后重新挂接该席位。新版 host 连到旧版 relay 时回退到 create。

relay 已执行房间 12 小时寿命与“无 controller 时 10 分钟空闲”清理，清理任务每 30 秒运行一次。relay 还限制总房间数（默认 512，可由 `AURORA_MAX_ROOMS` 覆盖）和每连接消息速率。

### 2.3 UDP rendezvous（P2P 打洞）

这是独立于 WebSocket relay 的 UDP 服务协议，默认端口 `8766`。它只交换公网 UDP endpoint，不承载屏幕、控制消息、密码或 Noise 密钥。

探测包固定 29 字节：

| 偏移 | 长度 | 字段 | 说明 |
| --- | --- | --- | --- |
| 0 | 11 | magic | ASCII `AURORA-P2P1` |
| 11 | 9 | code | 9 位数字会话码，字符集同 relay |
| 20 | 1 | role | `1` = host，`2` = controller |
| 21 | 8 | nonce | 大端 `u64`，每次客户端启动随机生成 |

服务端从 UDP 源地址学习 `observed` endpoint，并维护 `code -> {host, controller}` 房间表。收到合法探测后回复一个 JSON 数据报（不换行、不压缩）：

```json
{"observed":"203.0.113.10:62000","role":"host","peer":"198.51.100.20:62001","expires_in_secs":120,"nonce":123456789}
```

- `observed`：服务端看到的发送方公网 UDP 地址。
- `peer`：同房间另一角色的最新地址；对方尚未出现时为 `null`。
- `nonce`：回显探测包 nonce，客户端据此丢弃过期或串话回复。
- `expires_in_secs`：当前房间在无新探测时的剩余寿命，默认 120 秒。

拿到 peer 后，双方从**同一个 UDP socket** 向对方发送打洞包：

```text
13 bytes: ASCII "AURORA-PUNCH1"
```

打洞包只是 NAT 穿透探测；真正的身份认证与机密性仍由 Noise 会话负责。服务端和打洞包都不提供加密，绝不能在这些 UDP 包上直接发送明文屏幕或控制数据。

### 2.4 P2P 数据面（QUIC + Noise）

打洞成功后，host/controller 把**同一个已打洞 UDP socket** 交给 Quinn，使用 ALPN `aurora-p2p-data/1` 建立一条 QUIC 双向流。QUIC 提供可靠有序流、重传、拥塞控制、路径 MTU 发现和 keep-alive；屏幕帧分片写入该流。QUIC 的 TLS 使用仓库内置静态自签证书，客户端明确跳过证书链/主机名校验——该证书不是信任锚，真正的认证来自内层 Noise。

每条 P2P 应用消息的线上格式：

```text
QUIC stream
  └─ u32 big-endian length
     ├─ 默认：Noise transport ciphertext
     │   └─ bincode HostMessage (FrameChunk / FrameRect / P2pHeartbeat / ...)
     └─ 协商明文画面后 host→controller：
        ├─ 0x00 + Noise transport ciphertext   （控制数据）
        └─ 0x01 + 明文 bincode HostMessage     （仅画面与光标）
```

P2P Noise 握手使用与 relay 相同的 `Noise_XXpsk3_25519_ChaChaPoly_BLAKE2s` 与密码/会话码 PSK，但 prologue 为：

```text
"aurora-p2p-data/v1/" + session_id[32]
```

`session_id = SHA-256("aurora-p2p-session/v1" || code || client_token || host_token)[0..32]` 的精确域分隔以实现为准。`client_token` 与 `host_token` 只能通过 relay 的已认证 Noise 会话交换：

```text
ControlMessage::P2pRequest { client_token: [u8;32] }
HostMessage::P2pAccept { generation: u32, host_token: [u8;32] }
HostMessage::P2pReject { reason: String }
HostMessage::P2pStatus { generation: u32, active: bool, reason: String }
HostMessage::P2pHeartbeat { generation: u32, seq: u64 }
ControlMessage::P2pAck { generation: u32, seq: u64 }
```

数据面规则：

- 控制消息（键鼠、画质、剪贴板、Ping/Bye 等）始终走 relay；P2P 只承载屏幕 `FrameChunk`/`FrameRect` 与 `P2pHeartbeat`。
- P2P 建连、打洞、QUIC、Noise 或数据任一步失败，或 5 秒无有效 P2P 数据（host 4 秒无 ACK），host 发送 `P2pStatus { active:false }` 并递增 generation，后续帧回到 relay；不允许降级为明文。
- `FrameChunk.generation` 与 relay 共用同一 frame 序列空间。客户端 `FrameGate` 按 `(generation, seq, offset)` 丢弃重复、旧 generation、乱序分片；relay 与 P2P 双路径不会重复注入同一帧。
- QUIC 的 `P2P_IDLE_TIMEOUT` 为 5 秒、keep-alive 1 秒；P2P 应用层心跳每 2 秒，host ACK 超时 4 秒，client 数据超时 5 秒。

服务端约束：总房间数默认 1024（`AURORA_P2P_MAX_ROOMS`），房间 120 秒无探测后清理，按来源 IP 令牌桶限流（默认 40 突发、20 个/秒），畸形或超长 UDP 包静默丢弃。`aurora-relay` 设置 `AURORA_P2P_BIND` 时会在同一进程启动该服务；也可以独立运行 `aurora-p2p-server`。
服务端约束：总房间数默认 1024（`AURORA_P2P_MAX_ROOMS`），房间 120 秒无探测后清理，按来源 IP 令牌桶限流（默认 40 突发、20 个/秒），畸形或超长 UDP 包静默丢弃。P2P rendezvous 服务已内置在 `aurora-relay` 中，默认启动；可通过 `AURORA_P2P_ENABLED=0` 关闭。

同一 UDP 端口还兼容 RFC 5389 的基础 STUN Binding 请求：识别 `0x0001` Binding Request 和 `0x2112A442` magic cookie，返回 `0x0101` Binding Success，并带 `XOR-MAPPED-ADDRESS` 属性。该实现没有 STUN 认证、MESSAGE-INTEGRITY、TURN Allocation 或中继能力，不能当作完整 STUN/TURN 服务。

### 2.5 Relay HTTP 页面与浏览器客户端

`aurora-relay` 同源提供以下 HTTP 资源，全部由二进制内嵌，不依赖外部 CDN：

| 路径 | 内容 |
| --- | --- |
| `/`、`/admin` | 管理员登录与在线客户端控制台 HTML |
| `/app` | 浏览器 controller HTML |
| `/assets/app.css`、`/assets/admin.js`、`/assets/app.js` | 控制台/客户端样式与 JS |
| `/assets/aurora_core.wasm` | `aurora-web-core` 编译产物 |
| `/api/status` | 公共聚合状态 JSON，控制台登录前也可读取 |
| `/api/admin/session`、`/api/admin/login`、`/api/admin/logout` | 管理员登录态与 Cookie |
| `/api/admin/overview` | 需管理员 Cookie；返回运行状态、在线 host/controller、完整会话码、IP 与连接时长 |
| `/api/info` | 原根 JSON（`service`/`protocol`/`websocket`） |
| `/health` | 存活检查，可选返回 P2P 状态 |

`/api/status` 只返回：`service`、`version`、`protocol`、`uptime_secs`、`rooms`、`max_rooms`、`hosts`、`controllers`、`last_activity_secs`、`p2p { enabled, rooms, max_rooms, probes, rejected, rate_limited }`。它不返回会话码、密码、PSK、密钥或房间成员详情。

`/api/admin/overview` 复用上述 `status` 聚合，并额外返回 `sessions[]`：`session_code`、`phase`、`can_control`、`created_secs_ago`、`idle_secs`、`host/controller { ip, connected_secs }`。管理员 Cookie 为 `HttpOnly`、`SameSite=Strict`、30 分钟滑动过期；登录尝试按来源 IP 限流。管理员接口仍不会返回密码、PSK、密钥、设备名或画面。

浏览器客户端复用与桌面 controller 完全相同的 relay 外层 JSON 和 Noise 消息格式：

1. 浏览器通过 `WebSocket /ws` 发送 `join {code}`。
2. 收到 `joined` 后，WASM 内调用与 Rust 相同的 `Noise_XXpsk3_25519_ChaChaPoly_BLAKE2s` 作为 initiator，`msg1/msg2/msg3` 均 base64 后放进 `payload`。
3. 握手完成后发送 `Hello`，处理 `Welcome`、`FrameChunk`、`FrameRect`、`Pong`、`Notice`、`SecureDesktop`、`Bye`；发送 `PointerMove`、`MouseButton`、`Wheel`、`Key`、`Ping`、`Bye`。
4. `FrameChunk`/`FrameRect` 的 bincode 解码、`FrameGate` 去重、`FrameAssembler` 重组均在 WASM 内完成；JS 只负责 WebSocket、base64、JPEG Blob/Canvas 绘制（全帧重绘、矩形补丁按 `x/y` 落到既有画布上）和输入事件采集。

安全约束：

- 密码只在浏览器内用于 Argon2id 派生 PSK，不发送给 relay；PSK 与 Noise 密钥不出 WASM 内存边界。
- 不得实现“relay 代理解密”或明文降级路径。
- `Welcome` 必须校验 `version == 7` 且 `session_code` 归一化后与用户输入一致；否则拒绝会话。
- 浏览器当前不支持 P2P，仅走 relay 密文转发；不实现剪贴板、文件传输、显示器选择。

## 3. 会话码与密码

### 3.1 会话码

- 展示格式：9 位数字，界面按三位一组显示，例如 `123 456 789`。
- 实际字符数：9。
- 字符集：`0123456789`。
- 输入时忽略所有非数字字符。
- 校验失败返回 `invalid_code`。
- 会话码只提供房间寻址，不提供机密性、身份认证或抗暴力破解能力。

示例：`123456789`。

### 3.2 密码

- 手工输入最低 12 个字符，最多 128 个字符。
- 自动生成 16 个字符，来自大小写字母与数字（排除易混淆字符）。
- 拒绝纯数字密码。
- 拒绝字符种类少于 3 种的密码，例如 `aaaaaaaaaaaa`。
- 不得使用 6 位数字、会话码本身或会话码片段作为密码。
- 密码通过可信渠道单独传递，不能与会话码一起公开张贴。

### 3.3 PSK 派生

```text
code       = normalize_code(input)          # 000000000 (9 位数字)
salt_input = "aurora-desk/psk-salt/v1/" + code
salt       = SHA-256(salt_input)[0..16]     # 16 bytes
PSK        = Argon2id(
               password = UTF-8(password),
               salt     = salt,
               m_cost   = 19 * 1024 KiB,
               t_cost   = 2,
               p_cost   = 1,
               output   = 32 bytes
             )
```

派生结果必须保存在 `Zeroizing<[u8; 32]>` 中。salt 是公开值，但绑定会话码可避免不同房间意外复用同一 PSK。不得把密码或 PSK 写入日志、错误消息、URL 或 relay JSON。

## 4. Noise 握手

协议名：

```text
Noise_XXpsk3_25519_ChaChaPoly_BLAKE2s
```

角色与顺序：

```mermaid
sequenceDiagram
    participant C as Controller（initiator）
    participant H as Host（responder）
    C->>H: msg1 = e
    H->>C: msg2 = e, ee, s, es
    C->>H: msg3 = s, se
    Note over C,H: 双方进入 transport mode
```

固定约定：

- controller 永远是 initiator，先发 msg1。
- host 永远是 responder。
- PSK 使用 `Builder::psk(3, &psk)` 装入第 3 个 PSK 位置。
- 握手消息不额外套 bincode，每条握手消息直接作为一个 relay `payload`。
- 握手完成后，每条 Noise transport message 对应一个 `payload`，明文是一条 bincode `ControlMessage` 或 `HostMessage`。
- 协议版本必须为 `6`；`Hello.version` 与 `Welcome.version` 不匹配时应拒绝会话。
- 浏览器客户端使用同一协议名、同一 PSK 派生参数，由 `aurora-web-core` 内嵌的 snow/Argon2id 实现完成握手；固定向量测试要求 Rust 与 WASM 的 `msg1/msg2/msg3` 长度、握手哈希和密文互解一致。不许手写一套近似协议或放宽握手校验。

错误密码必须导致 Noise 握手失败。协议测试 `wrong_password_fails_the_handshake` 通过；Windows 本机真实 relay 路径也已验证错误密码无法建立会话、host 不会发送帧。不得把“UI 显示密码错误”当成唯一验证。

## 5. 应用消息

### 5.1 控制消息：controller -> host

使用 `bincode` 序列化 `ControlMessage`，编码后上限 62 KiB（文件分片为 60 KiB，仍必须满足 `MAX_WIRE_PAYLOAD`）。

| 消息 | 关键字段 | 说明 |
| --- | --- | --- |
| `Hello` | `version`、`client_name`、`client_os` | 每个会话首条应用消息 |
| `RequestKeyframe` | 无 | 请求完整关键帧 |
| `SetQuality` | `quality`、`max_width`、`target_fps`、`monitor_id` | 画质与帧率控制 |
| `PointerMove` | `monitor_id`、`x`、`y` | 坐标为目标采集帧内的归一化 `0.0..1.0` |
| `MouseButton` | `button`、`action` | 左/右/中键，按下或抬起 |
| `Wheel` | `horizontal`、`vertical` | 滚轮增量 |
| `Key` | `Text` / `Down` / `Up` | 文本输入或按键事件 |
| `ClipboardText` | `text` | 双向 UTF-8 文本同步，默认开启，上限 12 KiB |
| `ClipboardImage` | `width`、`height`、`total_len`、`offset`、`data` | 双向 PNG 图片剪贴板，60 KiB 分片、须按序重组、解码上限 4096×4096、编码后上限 4 MiB、默认开启 |
| `FileOffer` / `FileAccept` / `FileChunk` / `FileComplete` / `FileCancel` / `FileDigest` | 见 5.4 | 桌面客户端已实现；浏览器不支持 |
| `P2pRequest` | `client_token: [u8;32]` | 请求建立 P2P 数据面；token 只经 relay Noise |
| `P2pAck` | `generation`、`seq` | 确认收到 P2P 帧/心跳，走 relay 控制面 |
| `Ping` | `sequence` | 应用层保活 |
| `Bye` | 无 | 正常结束 |

`QualityUpdate` 默认值为质量 92、最大宽度 3840、目标 60 fps、未指定显示器。
host 把控制端下发的质量与分辨率视为原画偏好上限，目标帧率钳制到 30–120；
整帧写包或编码耗时超出帧预算时可在宿主内部逐级降分辨率、质量和帧率（最低 15 fps），恢复后回升到偏好值。
坐标必须限制在 `0.0..=1.0`；host 会根据 `monitor_id` 找到显示器，把归一化坐标映射到 DPI 缩放后的逻辑桌面坐标再注入。当前 Windows `enigo` 注入路径不是物理像素坐标。

### 5.2 host 消息：host -> controller

| 消息 | 关键字段 | 说明 |
| --- | --- | --- |
| `Welcome` | `version`、`host`、`session_code` | 握手后首个应用消息 |
| `P2pAccept` | `generation`、`host_token: [u8;32]` | 接受 P2P 请求并绑定 session id |
| `P2pReject` | `reason` | 拒绝 P2P，继续 relay |
| `P2pStatus` | `generation`、`active`、`reason` | P2P 激活/回退状态 |
| `P2pHeartbeat` | `generation`、`seq` | P2P 应用层心跳 |
| `FrameChunk` | 见下文 | JPEG 帧分片 |
| `FrameRect` | 见下文 | JPEG 局部区域分片（协议 v4） |
| `ClipboardText` | `text` | 双向 UTF-8 文本同步，默认开启，上限 12 KiB |
| `ClipboardImage` | `width`、`height`、`total_len`、`offset`、`data` | 双向 PNG 图片剪贴板（协议 v5 起），其余同上 |
| `FileOffer` / `FileAccept` / `FileChunk` / `FileComplete` / `FileCancel` / `FileDigest` | 见 5.4 | 桌面客户端已实现；浏览器不支持 |
| `Pong` | `sequence` | 对应 `Ping` |
| `Notice` | `level`、`text` | 面向用户的提示，不得包含秘密 |
| `SecureDesktop` | `active`、`interactive`、`reason` | 被控端进入/离开 Windows Winlogon 安全桌面；`interactive=true` 仅用于真实锁屏且安全桌面助手已就绪，此时控制端键鼠会转发到 Winlogon；UAC 安全桌面始终为 `false`，host 不注入 |
| `Bye` | `reason` | 正常结束 |

注意：帧消息名是 `FrameChunk` 与 `FrameRect`，不存在名为 `Frame` 的线上消息。

### 5.3 FrameChunk

```text
FrameChunk {
    seq: u64,
    generation: u32,
    monitor_id: u32,
    codec: Jpeg,
    width: u32,
    height: u32,
    timestamp_ms: u64,
    keyframe: bool,
    total_len: u32,
    offset: u32,
    data: Vec<u8>,
}
```

约束：

- `generation = 0` 表示纯 relay；P2P 激活或回退后递增。旧 generation 的数据即使 `seq` 更大也必须丢弃。
- `total_len` 必须大于 0 且不超过 8 MiB。
- 单块 `data` 不超过 60 KiB；编码后的整条 `HostMessage` 必须满足 `MAX_WIRE_PAYLOAD`。
- 所有块必须按 `offset` 连续、从 0 开始；乱序或越界立即拒绝。
- 同一 `seq` 的元数据必须一致；`FrameAssembler` 已校验 `monitor_id`、编码格式、分辨率、时间戳、`keyframe` 和 `total_len` 中途不变，不一致立即拒绝。`timestamp_ms` 是整帧采集时间，host 必须为同一帧的所有分片复用同一个值。
- 同一 controller 最多保留 4 个未完成帧；超过时丢弃最老的未完成帧。
- 重组超时为 2 秒；`aurora-client` 连接循环每 2 秒调用 `FrameAssembler::sweep` 清理过期未完成帧。
- 完成条件是 `next_offset == total_len`；完成前不得把部分数据当作 JPEG 显示。

#### 5.3.1 FrameRect（局部区域更新）

```text
FrameRect {
    seq: u64,
    generation: u32,
    monitor_id: u32,
    codec: Jpeg,
    frame_width: u32,
    frame_height: u32,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    timestamp_ms: u64,
    keyframe: bool,
    total_len: u32,
    offset: u32,
    data: Vec<u8>,
}
```

约束（在 `FrameChunk` 全部约束之上追加）：

- `frame_width × frame_height` 是控制器保留画布的尺寸；JPEG payload 解码结果尺寸必须恰为 `width × height`，且 `x + width ≤ frame_width`、`y + height ≤ frame_height`，越界立即拒绝。
- `keyframe` 恒为 `false`；整帧重同步使用 `FrameChunk`，不做覆盖整幅画布的 `FrameRect`。
- host 的检测网格为 64×64 瓦片（8 的倍数，与 JPEG 宏块对齐），矩形为差异瓦片外接框；面积超过画布 65% 时改用整帧；每 300 个局部帧（或 P2P 路径切换、关键帧请求、分辨率变化、对端检测到序号缺口）必须整帧重同步。
- 帧序列跨 `FrameChunk`/`FrameRect` 共享同一 `seq` 空间与 `FrameGate` 判定；`FrameAssembler` 用 `rect` 元数据参与一致性校验。

### 5.4 文件传输

桌面客户端已实现双向文件传输，浏览器 `/app` 不支持。文件消息全部经当前 Noise 会话加密，走 relay 可靠控制通道，不使用 UDP P2P；relay 仍只看到密文。

上传（controller -> host）：

1. controller 发送 `FileOffer { transfer_id, name, size, sha256 }`；`sha256` 为 `[0u8; 32]`（`FILE_DIGEST_PENDING`）表示摘要稍后随 `FileDigest` 送达，不需要预先读完整文件。
2. host 校验名称、大小并创建接收状态；成功回 `FileAccept`，失败回 `FileCancel`。
3. controller 按 `offset` 从 0 递增发送 `FileChunk`，单块 `data` 不超过 60 KiB。
4. controller 在最后一块之后发送 `FileDigest { transfer_id, sha256 }`，再发送 `FileComplete`；host 校验已收字节数和摘要，flush 后把同目录临时文件原子改名为最终文件，成功回 `FileComplete`，失败回 `FileCancel`。
5. 任一侧可发送 `FileCancel`；接收端删除临时文件。取消后重传必须从 0 开始，没有断点续传。

下载（host -> controller）：

1. host 以 `--share-dir` 启动时，只读取该目录顶层普通文件的元数据（跳过符号链接、目录和超过 4 GiB 的文件，最多 16 个），发送 `HostMessage::FileOffer { sha256: [0u8; 32] }`。枚举阶段不预哈希，不阻塞首帧。协议没有目录浏览/任意路径读取接口。
2. controller 对一个 offer 回 `FileAccept`；host 在按 60 KiB 分片读取文件的同时增量计算 SHA-256，最后依次发送 `FileDigest` 与 `FileComplete`。
3. controller 使用与上传相同的临时文件 + 长度 + SHA-256 + 原子改名流程落盘；`FileDigest` 必须先于 `FileComplete` 到达，否则拒绝落盘并发送 `FileCancel`。

限制与标识：

- 单文件上限 4 GiB；`MAX_FILE_CHUNK = 60 KiB`；单条控制消息上限 62 KiB。
- 同一 host 会话同一时刻最多一个上传和一个下载；不能并发多个上传或多个下载。
- controller 发起的上传 `transfer_id` 从 `0x8000_0000` 起，host 文件 offer 从 1 起，避免两个方向的完成/取消消息混淆。
- 文件名只允许单个路径组件；拒绝 `..`、`.`、`/`、`\\`、NUL、Windows 保留设备名、`.aurora-` 前缀和符号链接目标。
- 接收端默认保留 512 MiB 磁盘空间；host 另有 `file_receive_quota_bytes` 目录总量配额（`--receive-quota-gb`，默认 16 GiB，0 表示不限）。
- 浏览器客户端只实现画面与键鼠，不支持文件传输；不要向浏览器宣传该能力。

## 6. 保活与重连

- relay 层 `ping` / `pong` 用于连接存活检测。
- 应用层 `ControlMessage::Ping { sequence }` 与 `HostMessage::Pong { sequence }` 用于确认端到端会话仍在。
- 应用层心跳间隔 8 秒，认证后 30 秒未收到任何被控端消息则 controller 判定链路失效并进入重连。
- host 同样在 30 秒未收到任何控制消息时终止当前会话并进入既有重试流程。
- 重连必须重新执行完整 Noise 握手。不得复用旧 `TransportState`、旧 nonce 或旧会话密钥。
- 重连后 controller 应发送 `Hello`，host 回 `Welcome`，然后 controller 发送 `RequestKeyframe`。
- `aurora-client` 有连接失败后的指数退避重连与重新握手；host 最多重试 5 次。认证后心跳超时已接入。Windows 本机已实测 relay 进程重启后的完整重连：host 重新创建房间、client 重新 join 并完成新的 Noise 握手，第二会话帧序号重新从 1 开始。跨公网/弱网重连仍未验收。

## 7. 文件与剪贴板边界

文件传输在桌面客户端已实现（见 5.4），浏览器不支持：

- 单个文件最大 4 GiB，块上限 60 KiB；编码后的文件块必须同时满足 62 KiB 控制消息上限与 Noise `MAX_WIRE_PAYLOAD`。
- `FileOffer.name` 必须是单个文件名；接收端调用 `safe_file_name`。
- 拒绝 `..`、`.`、`/`、`\`、绝对路径、NUL、Windows 保留设备名、以 `.aurora-` 开头的名字。
- 写入前调用 `safe_destination`；若目标已存在，生成 `name (1).ext` 等候选名。
- 不跟随符号链接；`OutgoingFile` 与共享目录扫描都跳过符号链接，`safe_destination` 拒绝符号链接目标。
- 接收方先写同目录 `.aurora-part-*` 临时文件，校验长度与 SHA-256 后 flush 并原子改名；失败或取消删除临时文件。摘要可由 offer 预先携带，也可由 `FileDigest` 在最后一块后补发；没有摘要不得完成落盘。
- 接收前检查目标卷剩余空间（默认保留 512 MiB）和 host 配置的目录总量配额（默认 16 GiB），超出直接拒绝。
- 文件传输默认关闭；host 只有配置 `--receive-dir`（接收上传）或 `--share-dir`（提供下载）才启用对应方向。

文本剪贴板上限 12 KiB，随单条控制消息传输；图片剪贴板为 RGBA，未实现。剪贴板可能包含密码、令牌和隐私内容，GUI 默认开启，可在「共享选项」中关闭；host CLI 需显式加 `--clipboard`。

## 8. 中继可见性与限制

relay 能看到：

- 房间码；
- 每条消息的密文长度与 Base64 长度；
- 连接时间、消息时序、频率和断开时间；
- 客户端 IP（部署层可见）。

relay 不能看到：

- 密码或 PSK；
- Noise 明文、屏幕内容、键鼠事件、剪贴板内容、文件名；
- 会话密钥。

relay 当前限制：

- 单房间 2 人；
- 单条 WebSocket JSON 消息不超过 256 KiB；
- 单个二进制 `payload` 密文不超过 65,535 字节；
- 单房间 60 秒内最多 10 次加入尝试，超过后返回 `rate_limited`；
- 按来源 IP 60 秒内最多 60 次加入尝试、最多 8 个活跃房间、10 分钟内最多 20 次建房尝试；`AURORA_TRUST_PROXY=1` 时使用可信代理提供的客户端 IP；
- 总房间数默认 512，可由 `AURORA_MAX_ROOMS` 配置；
- 房间寿命 12 小时，无 controller 时 10 分钟空闲清理。

仍未实现的是能区分“密码错误”的按来源 IP 失败次数统计与锁定、指数退避。relay 只看到密文，无法判断 Noise 握手结果；加入尝试限流可以降低在线猜测速率，但不能替代完整的暴力破解防护。

## 9. 浏览器客户端兼容性

- 浏览器 controller 必须实现的控制消息：`Hello`、`SetQuality`、`RequestKeyframe`、`PointerMove`、`MouseButton`、`Wheel`、`Key`、`Ping`、`Bye`、`P2pRequest`（一期不发）。
- 浏览器 controller 必须处理的 host 消息：`Welcome`、`FrameChunk`、`FrameRect`、`Pong`、`Notice`、`SecureDesktop`、`Bye`；`P2pAccept/P2pReject/P2pStatus/P2pHeartbeat` 当前忽略。
- 已实测：Edge/Chromium 与 Firefox 161.0.1 均能打开 `/app`，WASM 自检哈希一致，并收到真实 `1600×900` JPEG 帧（Firefox `169377` 字节、`frames=7`；Edge `169403` 字节、`frames>0`）。
- Safari 未实机验收，当前不作兼容性承诺；`app.html` 不得写“Safari 可用”。
- 同一 host 可容纳 1 个控制端与最多 3 个只读观看端，桌面与浏览器客户端可混合连接。
- 浏览器一期只支持 relay 数据面：无 P2P、无剪贴板、无文件传输、无显示器选择（默认 `monitors[0]`）。
- WASM 与 JS 无法像 Rust 的 `Zeroizing` 一样保证内存清零；密码输入框在握手后清空，但不能把浏览器内存清零宣传成与桌面实现同等级别。

## 10. 兼容性与变更规则

- 协议版本为 `6`；任何不兼容的字段、顺序或握手变化都必须提升版本。
- 新增可选字段必须评估 bincode 的兼容性；不能假设旧客户端会忽略未知字段。
- 长度上限只能收紧或按版本切换，不能在未升版本时放宽到旧端无法处理的大小。
- 文档与 `aurora-proto` 常量不一致时，以实现为准，并立即修正文档。
