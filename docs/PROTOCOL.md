# Aurora Desk 协议契约

本文固定 Aurora Desk `0.1.0` 的线上协议。字段、长度和顺序以 `crates/aurora-proto/src/lib.rs` 为准；本文区分已经实现的行为与仍未补齐的边界检查。

协议版本：`1`。所有整数使用 little-endian 的 bincode 表示；relay 外层 JSON 不受此影响。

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

当前 `MAX_WS_MESSAGE = 2 MiB`，`MAX_WIRE_PAYLOAD = 60 KiB`，relay 对单个 `payload` 的密文上限为 768 KiB。Noise 单条明文上限为 65535 字节，其中包含 AEAD 开销；应用层发送前必须保证 `plaintext.len() + 16 <= 65535`。`SecureSession::seal` 已执行该检查。

## 2. Relay 外层 JSON

### 2.1 client -> relay

```json
{"type":"create","code":"ABC-DEF-GHJ"}
{"type":"join","code":"ABC-DEF-GHJ"}
{"type":"payload","data":"BASE64_NOISE_BYTES"}
{"type":"leave"}
{"type":"ping"}
```

| 消息 | 字段 | 约束 |
| --- | --- | --- |
| `create` | `code` | 规范化后的 `XXX-XXX-XXX`；host 注册房间 |
| `join` | `code` | 同一格式；controller 加入已有房间 |
| `payload` | `data` | 标准 Base64 字符串，解码后为一条完整 Noise 消息 |
| `leave` | 无 | 主动离开当前房间 |
| `ping` | 无 | 应用层保活，relay 回 `pong` |

### 2.2 relay -> client

```json
{"type":"created","code":"ABC-DEF-GHJ","expires_in_secs":43200}
{"type":"joined","code":"ABC-DEF-GHJ"}
{"type":"peer_joined"}
{"type":"peer_left"}
{"type":"payload","data":"BASE64_NOISE_BYTES"}
{"type":"error","error":"room_full"}
{"type":"error","error":{"protocol":"bad frame"}}
{"type":"pong"}
```

`RelayError` 无内部标签：单元变体序列化为字符串，`Protocol(String)` 序列化为 `{"protocol":"..."}`。错误必须放在独立的 `error` 字段，不能与 `RelayServerMessage` 共用 `type` 标签。该结构已由 `relay_error_frames_are_valid_json_without_duplicate_keys` 测试覆盖，断言每条消息只有一个 `type` 键并可往返解析。

房间规则：1 个 host + 1 个 controller。`create` 建立 host 房间；第二个 `create` 同一码必须冲突；`join` 必须在 host 已存在且 controller 位为空时成功。`leave` 或断线后释放对应席位；host 离开会移除房间并通知 controller，controller 离开会保留房间并通知 host。

relay 已执行房间 12 小时寿命与“无 controller 时 10 分钟空闲”清理，清理任务每 30 秒运行一次。relay 还限制总房间数（默认 512，可由 `AURORA_MAX_ROOMS` 覆盖）和每连接消息速率。

## 3. 会话码与密码

### 3.1 会话码

- 展示格式：`XXX-XXX-XXX`，总长 11 个 ASCII 字符。
- 实际字符数：9。
- 字符集：`23456789ABCDEFGHJKLMNPQRSTUVWXYZ`。
- 大小写不敏感；输入时忽略所有非字母数字字符，再统一转大写。
- 校验失败返回 `invalid_code`。
- 会话码只提供房间寻址，不提供机密性、身份认证或抗暴力破解能力。

示例：`7K4-PQ2-MNX`。示例中的 `0`、`1`、`I`、`O` 不属于字符集。

### 3.2 密码

- 手工输入最低 12 个字符，最多 128 个字符。
- 自动生成 16 个字符，来自大小写字母与数字（排除易混淆字符）。
- 拒绝纯数字密码。
- 拒绝字符种类少于 3 种的密码，例如 `aaaaaaaaaaaa`。
- 不得使用 6 位数字、会话码本身或会话码片段作为密码。
- 密码通过可信渠道单独传递，不能与会话码一起公开张贴。

### 3.3 PSK 派生

```text
code       = normalize_code(input)          # XXX-XXX-XXX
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
- 协议版本必须为 `1`；`Hello.version` 与 `Welcome.version` 不匹配时应拒绝会话。

错误密码必须导致 Noise 握手失败。协议测试 `wrong_password_fails_the_handshake` 通过；Windows 本机真实 relay 路径也已验证错误密码无法建立会话、host 不会发送帧。不得把“UI 显示密码错误”当成唯一验证。

## 5. 应用消息

### 5.1 控制消息：controller -> host

使用 `bincode` 序列化 `ControlMessage`，编码后上限 16 KiB。

| 消息 | 关键字段 | 说明 |
| --- | --- | --- |
| `Hello` | `version`、`client_name`、`client_os` | 每个会话首条应用消息 |
| `RequestKeyframe` | 无 | 请求完整关键帧 |
| `SetQuality` | `quality`、`max_width`、`target_fps`、`monitor_id` | 画质与帧率控制 |
| `PointerMove` | `monitor_id`、`x`、`y` | 坐标为目标采集帧内的归一化 `0.0..1.0` |
| `MouseButton` | `button`、`action` | 左/右/中键，按下或抬起 |
| `Wheel` | `horizontal`、`vertical` | 滚轮增量 |
| `Key` | `Text` / `Down` / `Up` | 文本输入或按键事件 |
| `ClipboardText` | `text` | P1，未实现 |
| `ClipboardImage` | `width`、`height`、`rgba` | P1，未实现 |
| `FileOffer` / `FileAccept` / `FileChunk` / `FileComplete` / `FileCancel` | 见代码定义 | P1，未实现 |
| `Ping` | `sequence` | 应用层保活 |
| `Bye` | 无 | 正常结束 |

`QualityUpdate` 默认值为质量 72、最大宽度 1600、目标 20 fps、未指定显示器。坐标必须限制在 `0.0..=1.0`；host 会根据 `monitor_id` 找到显示器，把归一化坐标映射到 DPI 缩放后的逻辑桌面坐标再注入。当前 Windows `enigo` 注入路径不是物理像素坐标。

### 5.2 host 消息：host -> controller

| 消息 | 关键字段 | 说明 |
| --- | --- | --- |
| `Welcome` | `version`、`host`、`session_code` | 握手后首个应用消息 |
| `FrameChunk` | 见下文 | JPEG 帧分片 |
| `ClipboardText` / `ClipboardImage` | P1 | 未实现 |
| `FileOffer` / `FileAccept` / `FileChunk` / `FileComplete` / `FileCancel` | P1 | 未实现 |
| `Pong` | `sequence` | 对应 `Ping` |
| `Notice` | `level`、`text` | 面向用户的提示，不得包含秘密 |
| `Bye` | `reason` | 正常结束 |

注意：帧消息名是 `FrameChunk`，不存在名为 `Frame` 的线上消息。

### 5.3 FrameChunk

```text
FrameChunk {
    seq: u64,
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

- `total_len` 必须大于 0 且不超过 8 MiB。
- 单块 `data` 不超过 60 KiB；应用层按 `MAX_WIRE_PAYLOAD` 控制编码后的 Noise 明文大小。
- 所有块必须按 `offset` 连续、从 0 开始；乱序或越界立即拒绝。
- 同一 `seq` 的元数据必须一致；接收端应校验 `monitor_id`、分辨率、时间戳和 `keyframe` 不发生中途变化。当前 `FrameAssembler` 尚未校验该一致性，属于已知缺口。
- 同一 controller 最多保留 4 个未完成帧；超过时丢弃最老的未完成帧。
- 重组超时目标为 2 秒；超时帧必须清理。`FrameAssembler::sweep(now_ms, max_age_ms)` 已提供并有单测，但 `aurora-client` 尚未在连接循环中驱动它。
- 完成条件是 `next_offset == total_len`；完成前不得把部分数据当作 JPEG 显示。

## 6. 保活与重连

- relay 层 `ping` / `pong` 用于连接存活检测。
- 应用层 `ControlMessage::Ping { sequence }` 与 `HostMessage::Pong { sequence }` 用于确认端到端会话仍在。
- 目标超时：15 秒没有收到任何帧或 pong 时标记链路降级；30 秒无响应则断开重连。当前 `aurora-client` 每 8 秒发送应用层 ping，但尚未实现认证后的 30 秒超时判定。
- 重连必须重新执行完整 Noise 握手。不得复用旧 `TransportState`、旧 nonce 或旧会话密钥。
- 重连后 controller 应发送 `Hello`，host 回 `Welcome`，然后 controller 发送 `RequestKeyframe`。
- `aurora-client` 有连接失败后的指数退避重连与重新握手；host 最多重试 5 次。认证后的心跳超时判定、显式 relay `leave` 发送与完整会话状态清理仍未完成，不能把重连描述为完整可用。

## 7. 文件与剪贴板边界

文件传输为 P1，当前仅定义了消息与路径净化函数：

- 单个文件最大 4 GiB，块上限 64 KiB。
- `FileOffer.name` 必须是单个文件名；接收端必须调用 `safe_file_name`。
- 拒绝 `..`、`.`、`/`、`\`、绝对路径、NUL、Windows 保留设备名、以 `.aurora-` 开头的名字。
- 写入前必须调用 `safe_destination`；若目标已存在，生成 `name (1).ext` 等候选名。
- 不得跟随符号链接；候选路径若为符号链接必须拒绝或跳过。
- 接收方必须先写入临时文件，校验长度与 SHA-256 后再原子改名。当前尚未实现传输流程。

文本剪贴板上限 1 MiB；图片剪贴板为 RGBA。剪贴板可能包含密码、令牌和隐私内容，默认不应自动同步，必须由用户显式触发。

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
- 单条 WebSocket 消息不超过 2 MiB；
- 单个 `payload` 密文不超过 768 KiB；
- 每连接按字节令牌桶：16 MiB/s，突发 24 MiB；
- 总房间数默认 512，可由 `AURORA_MAX_ROOMS` 配置；
- 房间寿命 12 小时，无 controller 时 10 分钟空闲清理。

尚未实现的是按房间码/IP 统计的密码失败次数与锁定；现有令牌桶只限制连接级字节速率，不能替代暴力破解防护。

## 9. 兼容性与变更规则

- 协议版本为 `1`；任何不兼容的字段、顺序或握手变化都必须提升版本。
- 新增可选字段必须评估 bincode 的兼容性；不能假设旧客户端会忽略未知字段。
- 长度上限只能收紧或按版本切换，不能在未升版本时放宽到旧端无法处理的大小。
- 文档与 `aurora-proto` 常量不一致时，以实现为准，并立即修正文档。
