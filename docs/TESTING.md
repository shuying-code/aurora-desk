# Aurora Desk 测试与验收

本文给出 `0.1.0` 的可复现测试步骤和当前验收结论。原则：没运行过的验证不写成通过；GUI 截图不能替代真实远端帧；协议函数有单测不等于文件传输或剪贴板可用。

## 1. 当前结论

核对时间：`2026-12-05`。环境：Windows 11 `10.0.26200`，`rustc 1.97.1`，`cargo 1.97.1`。

| 检查 | 结果 |
| --- | --- |
| `cargo check --workspace --offline` | 通过；0 个项目代码警告，仅本机 LNK4044 链接器选项警告 |
| `cargo test -p aurora-relay --offline` | 通过：23/23；新增管理员登录、限流、Cookie、在线成员与 Secure Cookie 测试 |
| `cargo fmt --all -- --check` | 通过 |
| `cargo build --workspace --release --offline` | 通过 |
| 真实 relay + host + controller 回环 | 通过（Windows 本机） |
| UDP rendezvous 双进程打洞 | 通过（Windows 本机，连续 3 轮双端 `punch_ok`） |
| P2P 屏幕数据面三进程 smoke | 通过（Windows 本机，1600×900、`frame via_p2p=true`、UDP 计数增长） |
| relay 内嵌 P2P `/health` | 通过（Windows 本机，`p2p.rooms/probes` 增长） |
| 真实鼠标/键盘注入 | 通过（Windows 本机） |
| GUI 启动与三页截图 | 通过（Windows 本机） |
| 错误密码真实握手拒绝 | 通过 |
| relay 重启后自动重连 | 通过（Windows 本机，第二会话收到新帧） |
| 服务端 Web 控制台 | 通过（Chromium/Edge + Firefox 161.0.1 真实浏览器，3 秒自动刷新） |
| 管理员登录 + 在线客户端 + 浏览器接管 | 通过（`2026-12-06`：登录后看到 `K7P-9RX-M4N`，进入 `/app` 收到 `1600×900` 真实帧，随后列表显示 1 host + 1 controller） |
| 浏览器客户端 `/app` | 通过（Edge + Firefox 161.0.1 均收到真实 JPEG 帧；Edge 验证键鼠真实注入与 35 秒静置） |
| 多客户端并行 | 通过（两个 host + 桌面/浏览器两个 controller，`rooms=2 hosts=2 controllers=2`） |
| macOS/Linux 实机测试 | 未执行 |
| 剪贴板文本 | 代码与单测通过，默认开启；待双机实机验收 |
| 文件传输（桌面端双向） | 通过（Windows 本机：800033 字节上传 + 500035 字节下载，SHA-256 一致，无临时文件残留） |
| 剪贴板图片 | 未实现，不验收 |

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
cargo build --workspace --release --offline
```

测试计数：

```text
aurora-proto      21 passed
aurora-file        8 passed
aurora-relay      22 passed
aurora-p2p        19 passed
aurora-clipboard   1 passed
aurora-host       15 passed
aurora-client     15 passed
aurora-web-core    3 passed
```

`LNK4044: 无法识别的选项 /fuse-ld=lld` 来自本机 `rustflags` 环境，不是项目代码警告；本次 `cargo check --workspace --offline` 没有项目代码警告。`cargo test` 仍可能打印该链接器环境警告。

### 2.2 按 crate 运行

```powershell
$env:CARGO_TARGET_DIR = 'E:\Codex\2026-11-28\f-codex\work\aurora-build'
cargo test -p aurora-proto --offline
cargo test -p aurora-relay --offline
cargo test -p aurora-p2p --offline
cargo test -p aurora-host --offline
cargo test -p aurora-client --offline
cargo test -p aurora-web-core --offline
```

覆盖内容：

- 会话码生成、规范化、字符集与错误长度。
- 密码 12 位下限、16 位生成、纯数字/低多样性拒绝。
- Argon2id PSK 的确定性、密码绑定与会话码绑定。
- `Noise_XXpsk3` 相同密码握手、密文往返、错误密码失败。
- `FrameChunk` 重组、乱序拒绝、空分片拒绝、同 `seq` 元数据一致性、4 个 inflight 上限、超时清理。
- 控制消息 bincode 往返与 62 KiB 上限；60 KiB 文件分片同时满足控制消息与 Noise 单包上限。
- relay JSON base64、错误 JSON 无重复 `type` 键。
- relay 创建/加入房间、重复创建、满房、无效码、按房间/按来源 IP 加入尝试限流、单 IP 活跃房间与建房配额、可信代理头，以及真实 WebSocket 生命周期与 payload 转发。
- 管理员登录/登出、错误口令、按 IP 登录限流、30 分钟滑动 Cookie、`HttpOnly + SameSite=Strict`、可信 HTTPS 代理下的 `Secure`、未登录 401、受保护在线成员快照与完整会话码。
- P2P 探测帧编解码、host/controller 配对、nonce 换代清理旧 peer、房间过期、房间上限、按 IP 限流、畸形 UDP 包拒绝、基础 STUN Binding/XOR-MAPPED-ADDRESS、双 socket 打洞、等待期间缓存打洞包与大 JSON 回复不触发 Windows `WSAEMSGSIZE`。
- P2P 数据面：打洞后 QUIC + Noise 双向消息往返、错误 `session_id` 无法完成握手、60 KiB `FrameChunk` 跨多个 UDP datagram 传输、QUIC keep-alive/idle timeout、传输统计中的 UDP datagram/字节计数。
- P2P 回退与去重：`ClientP2p::deactivate` 后 generation 递增且继续接受 relay 帧、5 秒 P2P 数据超时判定、host 4 秒 ACK 超时判定、`FrameGate` 丢弃重复/旧 generation/乱序分片。
- 文件名穿越、绝对路径、Windows 保留名、NUL、符号链接目标与重名。
- `aurora-file`：临时文件原子改名、SHA-256/长度校验、延迟摘要与缺失摘要拒绝、目录配额/剩余空间拒绝、乱序与超限分片拒绝、哈希失败清理、发送分片边界、共享目录过滤。
- host 负显示器偏移、DPI 逻辑坐标映射、JPEG 下采样、同一帧所有分片共用时间戳。
- client 设置钳制、relay URL、按键映射、修饰键事件、状态判定、心跳超时判定。
- clipboard 文本为空/超限拒绝与 12 KiB 边界。
- relay Web 资源：`/`、`/admin`、`/app`、`/assets/app.css`、`/assets/admin.js`、`/assets/app.js`、`/assets/aurora_core.wasm` 同源返回；`/api/status` 不含房间码/密码/PSK 字段；`/api/admin/overview` 未登录返回 401；12 个并发状态请求互不影响。
- `aurora-web-core`：原生 Noise 握手、Hello/Welcome、多分片 JPEG、重复分片丢弃、鼠标控制互通；固定向量哈希与 WASM 一致；原生 RNG 桥接。

仍未自动覆盖（需要手动真实回环）：

- 多显示器实机切换（本机只有 1 台显示器）。
- macOS/Linux 采集和注入。
- 跨机剪贴板文本实机同步。
- 剪贴板图片（未实现）；文件传输跨公网/弱网与断点续传（本机 smoke 已覆盖基础双向、单遍摘要与配额拒绝）。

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
# 仅当 relay 只接受可信反向代理访问时启用，本机回环不要设置
# $env:AURORA_TRUST_PROXY = '1'
$env:RUST_LOG = 'aurora_relay=info,warn'
cargo run -p aurora-relay --offline
```

未设置 `AURORA_BIND` 时，relay 默认监听 `0.0.0.0:8765`（便于局域网客户端按 IP 直连），启动会打印明文监听警告；公网部署必须显式设为 `127.0.0.1:8765` 或私网地址并通过 TLS 反向代理暴露。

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
  --fps 30
```

host 参数：

```text
--relay --code --password --password-stdin --password-file --name --monitor --fps --no-input --clipboard --p2p --receive-dir --receive-quota-gb --share-dir --show-password --list-gpus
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
--relay --code --password --output --timeout --frames-only --reconnect --marker --p2p --require-p2p --upload --download --download-dir
```

也支持环境变量 `AURORA_RELAY`、`AURORA_CODE`、`AURORA_PASSWORD`、`AURORA_P2P`、`AURORA_REQUIRE_P2P`、`AURORA_SMOKE_OUTPUT`、`AURORA_DOWNLOAD_DIR`。它会：

1. 作为 Noise initiator 连接并完成握手。
2. 收到至少一帧真实 JPEG，解码为 RGBA 并保存 PNG。
3. 发送 `PointerMove`，检查 Windows 系统光标是否真实移动。
4. 发送 `ShiftLeft` 按下/抬起，检查系统按键状态。
5. 任一步失败时以非零状态退出。
6. 配置 `--p2p` 时，事件流会打印 `transport ... p2p_active/.../udp_sent/udp_received`；配置 `--require-p2p` 时，若首帧未走 P2P 会继续等待直到收到真实 P2P 帧，超时或只收到 relay 帧则非零退出。
7. 配置 `--upload` 时执行真实文件上传并等待被控端校验确认；配置 `--download` 时等待同名 `FileOffer`、接受并校验落盘 SHA-256；两者都失败则非零退出。

验收输出应包含类似内容（数值可因桌面环境变化）：

```text
connected host=... os=windows monitors=1
monitor id=65537 x=0 y=0 width=3840 height=2160 scale=1.5
barrier latency=3 ms
frame size=1280x720
jpeg bytes=45215
input cursor_before=(1340, 948) cursor_after_pointer=(410, 316) moved=true
key_injected=true key_released=true ctrl_c_down=true ctrl_c_released=true
```

跨机器或使用 macOS/Linux 主控端时，请加 `--frames-only`。该模式验证认证、真实帧解码及 PNG 输出，键鼠全程不发送。被控端关闭键鼠的共享也可用此模式验收。默认键鼠自检读取主控端本地的 Windows 光标和按键状态，仅适用于主控端与被控端同机同桌面运行。

跨系统键鼠请在被控端打开一个空白编辑器，以客户端依次测试输入文本及标点、拖动选择、横纵滚轮和鼠标点击。分别记录正向和反向连接的结果，并在高 DPI 屏幕检查四角定位。

### 3.4 已验证的回环记录

`2026-12-04` 本轮 Windows 实机结果：

```text
relay: 127.0.0.1:18765
host monitor: id=65537  x=0 y=0 width=3840 height=2160 scale=1.5
remote frame: 1280x720, JPEG 45215 bytes
barrier latency: 3 ms, 2 ms, 5 ms, 0 ms, 1 ms, 1 ms
mouse: (1340,948) -> (410,316), moved=true
ShiftLeft: down=true, released=true
host log: pointer injected ... px=410 py=316
host log: mouse button injected button=Left action=Up
host log: key injected kind=down/up chars=0 (no key text)
```

证据文件：

```text
E:\Codex\2026-12-04\curl-https-api-moark-com-v1-2\outputs\aurora-smoke-evidence-2026-12-04.txt
E:\Codex\2026-12-04\curl-https-api-moark-com-v1-2\outputs\aurora-smoke-frame-2026-12-04.png
```

上一轮 `2026-11-28` 的 1600×900 证据仍保留：

```text
E:\Codex\2026-11-28\_coord\artifacts\aurora-desk\s1-final-6\evidence.txt
E:\Codex\2026-11-28\_coord\artifacts\aurora-desk\s1-final-6\aurora-remote-frame.png
E:\Codex\2026-11-28\f-codex\outputs\aurora-gui-connect.png
E:\Codex\2026-11-28\f-codex\outputs\aurora-gui-share.png
```

上一轮 `2026-11-28` 源码快照内容哈希（仅历史证据；当前源码已包含本轮 relay 限流与重连改动）：

```text
2799cd62f9cc1fe48ef4293cb7f55d6595b39de848396cd8569e29c918b3bc66
```

### 3.5 relay 重启重连验收

`aurora-smoke` 支持 `--reconnect --marker <文件>`：收到首帧后写入标记文件，然后等待 `Reconnecting`、重新 `Connected` 和第二个会话的首帧；任一步超时或认证失败都会非零退出。

步骤：

1. 按 3.1–3.3 启动 relay、host 和 smoke，smoke 额外加 `--reconnect --marker <临时标记文件> --timeout 90`。
2. 看到首帧和标记文件后，强制结束 relay 进程。
3. 约 1 秒后在原端口重启 relay；host 会重新 create 房间，client 会重新 join 并完成新的 Noise 握手。
4. 预期 smoke 输出包含 `first session frame seq=...`、至少一次 `reconnect attempt=`、`reconnected host=...` 和 `second session frame seq=...`，且两次会话的 seq 都从 1 开始。

`2026-12-04` 实测输出：

```text
first session frame seq=1
reconnect attempt=1 reason=IO error: 远程主机强迫关闭了一个现有的连接。 (os error 10054)
reconnect attempt=2 reason=无法加入会话: RoomMissing
reconnected host=DESKTOP-KGNTF5P
second session frame seq=1
frame size=1280x720
jpeg bytes=127051
input cursor_before=(3, 709) cursor_after_pointer=(410, 316) moved=true
key_injected=true key_released=true ctrl_c_down=true ctrl_c_released=true
```

证据文件：

```text
E:\Codex\2026-12-04\curl-https-api-moark-com-v1-2\outputs\aurora-reconnect-evidence-2026-12-04.txt
E:\Codex\2026-12-04\curl-https-api-moark-com-v1-2\outputs\aurora-reconnect-frame-2026-12-04.png
```

### 3.6 UDP rendezvous / 打洞验收

终端 1，启动独立服务端：

```powershell
$env:CARGO_TARGET_DIR = 'E:\Codex\2026-11-28\f-codex\work\aurora-build'
$env:AURORA_P2P_BIND = '127.0.0.1:18766'
$env:AURORA_P2P_MAX_ROOMS = '8'
# P2P rendezvous is now built into aurora-relay; start relay with P2P enabled:
cargo run -p aurora-relay --release --offline
```

终端 2 和终端 3 分别运行 host/controller 探测（先启动哪个都行）：

```powershell
cargo run -p aurora-p2p --bin aurora-p2p-probe --release --offline -- `
  --server 127.0.0.1:18766 --code ABC-DEF-GHJ --role host --timeout 10

cargo run -p aurora-p2p --bin aurora-p2p-probe --release --offline -- `
  --server 127.0.0.1:18766 --code ABC-DEF-GHJ --role controller --timeout 10
```

预期两端都输出：

```text
local=127.0.0.1:<port> observed=127.0.0.1:<port> peer=127.0.0.1:<port>
punch_ok source=127.0.0.1:<port>
```

`2026-12-04` 实测连续 3 轮均是 host/controller 双端 `exit=0` 且 `punch_ok=True`。这只是同机回环 UDP，不证明真实 NAT 穿越。

relay 内嵌模式：设置 `AURORA_BIND=127.0.0.1:18775` 与 `AURORA_P2P_BIND=127.0.0.1:18776` 启动 `aurora-relay`，对 `http://127.0.0.1:18775/health` 请求应看到：

```json
{"service":"aurora-desk-relay","version":"0.1.0","protocol":3,"rooms":0,"max_rooms":8,"p2p":{"enabled":true,"rooms":1,"max_rooms":8,"probes":6,"rejected":0,"rate_limited":0}}
```

证据文件：

```text
E:\Codex\2026-12-04\curl-https-api-moark-com-v1-2\outputs\aurora-p2p-evidence-2026-12-04.txt
```

### 3.7 P2P 屏幕数据面三进程 smoke

目标是证明真实屏幕帧走的是打洞后的 UDP P2P，而不是只证明 relay 可用。需要三个独立进程：

1. relay 内置 P2P（UDP 127.0.0.1:18766）。
2. host 连接 relay，并加 `--p2p 127.0.0.1:18766`。
3. `aurora-smoke` 连接同一 relay，加 `--p2p 127.0.0.1:18766 --require-p2p`。

推荐端口与参数：

```powershell
# 终端 1：p2p rendezvous
$env:AURORA_P2P_BIND = '127.0.0.1:18766'
# P2P rendezvous is now built into aurora-relay; start relay with P2P enabled:
cargo run -p aurora-relay --release --offline

# 终端 2：relay
$env:AURORA_BIND = '127.0.0.1:18765'
cargo run -p aurora-relay --release --offline

# 终端 3：host（密码用 --password-file 或 --password-stdin，避免命令行泄漏）
cargo run -p aurora-host --release --offline -- `
  --relay ws://127.0.0.1:18765 --code ABC-DEF-GHJ --password-file <密码文件> `
  --p2p 127.0.0.1:18766 --fps 30

# 终端 4：smoke
$env:AURORA_PASSWORD = '<配对密码>'
cargo run -p aurora-client --bin aurora-smoke --release --offline -- `
  --relay ws://127.0.0.1:18765 --code ABC-DEF-GHJ --password $env:AURORA_PASSWORD `
  --p2p 127.0.0.1:18766 --require-p2p `
  --timeout 60 --output E:\Codex\2026-12-04\curl-https-api-moark-com-v1-2\outputs\aurora-p2p-data-frame-2026-12-04.png
```

测试结束后执行 `Remove-Item Env:AURORA_PASSWORD` 清除环境变量。

`2026-12-04` 实测结果（Windows 本机回环）：

```text
monitor: id=65537 width=3840 height=2160 scale_factor=1.5
frame size=1600x900
jpeg bytes=174303
frame via_p2p=true
transport p2p_active=true generation=1 p2p_frames=6 relay_frames=1 udp_sent=94 udp_received=909 p2p_bytes=1170350
host: P2P data path active generation=1 local=0.0.0.0:55574 remote=127.0.0.1:55572
host: P2P data stats generation=1 p2p_frames_sent=6 relay_frames_sent=1 p2p_app_frames=24 p2p_app_bytes=1047324 p2p_udp_datagrams_sent=784 p2p_udp_datagrams_received=84
```

该输出同时满足：`1600×900`、JPEG 超过 2 个 60 KiB 分片（至少 3 片）、`frame via_p2p=true`、P2P UDP datagram 双向计数非零。它仍只覆盖同机 UDP 回环；跨公网真实 NAT、弱网和网络切换未验收。

证据文件：

```text
E:\Codex\2026-12-04\curl-https-api-moark-com-v1-2\outputs\aurora-p2p-data-smoke-2026-12-04.txt
E:\Codex\2026-12-04\curl-https-api-moark-com-v1-2\outputs\aurora-p2p-data-frame-2026-12-04.png
```

### 3.8 服务端 Web 控制台验收

启动 relay 后打开 `http://127.0.0.1:18765/admin`（或 `/`）。确认：

- 服务名 `aurora-desk-relay`、版本 `0.1.0`、协议 `v3`。
- 运行时长每秒变化，`/api/status` 每 3 秒被请求一次。
- 房间数/上限、活跃 host/controller、P2P rooms/probes/rejected/rate_limited 正常显示。
- 页面无密码、PSK、密钥或完整会话码；所有动态文本通过 `textContent` 写入。
- 窄屏（390×844）布局可用。

`2026-12-04` 实测：

```text
Chromium/Edge 1280×900：uptime 1 分 37 秒 → 1 分 40 秒，service=aurora-desk-relay，protocol=v3
Firefox 161.0.1 390×844：uptime 1 分 39 秒 → 1 分 42 秒，service=aurora-desk-relay，protocol=v3
两个独立 Edge 实例同时打开：均显示 2 / 512 rooms、2 / 2 host/controller、P2P 已启用
无 console error，无 ABC-DEF-GHJ 房间码泄漏
```

证据文件：

```text
E:\Codex\2026-12-04\curl-https-api-moark-com-v1-2\outputs\aurora-admin-chromium-2026-12-04.png
E:\Codex\2026-12-04\curl-https-api-moark-com-v1-2\outputs\aurora-admin-firefox-2026-12-04.png
E:\Codex\2026-12-04\curl-https-api-moark-com-v1-2\outputs\aurora-admin-instance1-2026-12-04.png
E:\Codex\2026-12-04\curl-https-api-moark-com-v1-2\outputs\aurora-admin-instance2-2026-12-04.png
E:\Codex\2026-12-04\curl-https-api-moark-com-v1-2\outputs\aurora-admin-browser-evidence-2026-12-04.json
E:\Codex\2026-12-04\curl-https-api-moark-com-v1-2\outputs\aurora-admin-firefox-evidence-2026-12-04.json
```

### 3.9 浏览器客户端 `/app` 验收

启动 relay + host 后，浏览器打开 `http://<relay>/app`，填写 relay、会话码、密码并连接。验收必须证明：

- `window.AuroraCore.selfTest()` 返回固定哈希 `f63f7294e9257cbc98f317d01322ecf5342a4544c81b90466a6dc3cc36e1dc92`。
- `window.__aurora.frames > 0`，`window.__aurora.lastFrame.jpegBytes > 0`，canvas 尺寸等于真实帧尺寸。
- 连接成功后连接面板隐藏、远端画面可见。
- 鼠标移动改变系统光标，左键 down/up 与 Shift down/up 被 `GetAsyncKeyState` 真实检测。
- 页面静置 35 秒后仍保持连接且帧数继续增加（验证 Ping 定时器与心跳）。

`2026-12-04` 实测：

```text
Edge：1600×900，JPEG 169403 字节，frames>0；鼠标 moved=true，leftDown=true，leftUp=true，shiftDown=true，shiftUp=true；35 秒静置 connected=true，frames=363
Firefox 161.0.1：1600×900，JPEG 169377 字节，frames=7，connected=true，WASM 自检哈希一致
两种浏览器 console error 均为空
```

证据文件：

```text
E:\Codex\2026-12-04\curl-https-api-moark-com-v1-2\outputs\aurora-browser-client-frame-2026-12-04.png
E:\Codex\2026-12-04\curl-https-api-moark-com-v1-2\outputs\aurora-browser-client-evidence-2026-12-04.json
E:\Codex\2026-12-04\curl-https-api-moark-com-v1-2\outputs\aurora-browser-client-firefox-2026-12-04.png
E:\Codex\2026-12-04\curl-https-api-moark-com-v1-2\outputs\aurora-browser-client-firefox-evidence-2026-12-04.json
```

Safari 未实机验收；`app.html` 与 README 已按“Chromium/Firefox 实测、Safari 未实测”精确表述。

### 3.10 多客户端并行验收

目标：两个独立 host + 两个 controller（桌面 `aurora-smoke` 与浏览器 `/app`）同时在线，并有两个独立 admin 浏览器实例。实测步骤：

1. 启动 relay（本机 `19765`，P2P rendezvous `19766`）。
2. 启动 host A（`PAR-A2C-AAA`）与 host B（`PAR-B2D-BBB`，密码分别通过文件传入）。
3. 两个独立 Edge 进程分别打开 `/admin`。
4. 浏览器 `/app` 连接 host B，收到首帧后保持。
5. `aurora-smoke --reconnect --marker ...` 连接 host A，收到首帧后保持。
6. 轮询 `/api/status` 直到 `rooms=2, hosts=2, controllers=2`，并等待两个 admin 页面显示 `2 / 2`。

`2026-12-04` 实测：

```text
concurrentStatus: rooms=2, hosts=2, controllers=2, max_rooms=512, p2p.enabled=true
desktop session: 1280×720 PNG (914,078 bytes)
browser session: 1600×900 JPEG (169,477 bytes, frames=17)
admin instance 1: 2 / 2 peers, 2 / 512 rooms, P2P 已启用, 2 status requests
admin instance 2: 2 / 2 peers, 2 / 512 rooms, P2P 已启用, 2 status requests
```

证据文件：

```text
E:\Codex\2026-12-04\curl-https-api-moark-com-v1-2\outputs\aurora-multi-client-evidence-2026-12-04.json
E:\Codex\2026-12-04\curl-https-api-moark-com-v1-2\outputs\aurora-multi-client-browser-2026-12-04.png
E:\Codex\2026-12-04\curl-https-api-moark-com-v1-2\outputs\aurora-multi-desktop-frame-2026-12-04.png
E:\Codex\2026-12-04\curl-https-api-moark-com-v1-2\outputs\aurora-admin-instance1-2026-12-04.png
E:\Codex\2026-12-04\curl-https-api-moark-com-v1-2\outputs\aurora-admin-instance2-2026-12-04.png
```

### 3.11 文件传输双向 smoke

目标：用 relay + 独立 host + `aurora-smoke` 三进程验证 controller 上传和 host 共享目录下载，并确认 SHA-256 与临时文件清理。

准备：

1. `receive/`：host 接收 controller 上传的目录，对应 `--receive-dir`。
2. `share/`：host 提供给 controller 下载的目录，对应 `--share-dir`；其中放一个测试文件。
3. `upload-src.bin`：controller 本地上传文件。
4. `download/`：controller 的 `--download-dir`。

启动：

```powershell
# host
aurora-host --relay ws://127.0.0.1:19765 --code ABC-DEF-GHJ --password-file <密码文件> `
  --receive-dir <receive目录> --share-dir <share目录>

# controller
aurora-smoke --relay ws://127.0.0.1:19765 --code ABC-DEF-GHJ --password <密码> `
  --upload <upload-src.bin> --download <共享文件名> --download-dir <download目录> --timeout 90
```

`2026-12-05` 实测（Windows 本机回环）：

```text
file offer id=1 name=shared-report.bin size=500035 sha256=c9670f90...136e2
file progress Upload 0/800033
file progress Upload 61440/800033
file upload name=upload-src.bin bytes=800033 sha256=5a51c46f...5af9fd98 local=...\upload-src.bin
file progress Download 0/500035
file download name=shared-report.bin bytes=500035 sha256=c9670f90...136e2 path=...\download\shared-report.bin
frame size=1600x900 jpeg bytes=115000
```

落盘核对：`receive/upload-src.bin` 与 `download/shared-report.bin` 的 SHA-256 分别与源文件一致；接收目录 `.aurora-part-*` 临时文件计数为 0。该 smoke 也同时完成真实帧与键鼠注入验证。

证据文件：

```text
E:\Codex\2026-12-04\curl-https-api-moark-com-v1-2\outputs\aurora-file-smoke-2026-12-05.log
E:\Codex\2026-12-04\curl-https-api-moark-com-v1-2\outputs\aurora-file-transfer-evidence-2026-12-05.txt
E:\Codex\2026-12-04\curl-https-api-moark-com-v1-2\outputs\aurora-file2-smoke-2026-12-05.log
E:\Codex\2026-12-04\curl-https-api-moark-com-v1-2\outputs\aurora-final-acceptance-2026-12-05.txt
```

### 3.12 单遍摘要与 host 接收目录配额（2026-12-05）

目标：确认协议 v3 的 `FileOffer.sha256` 待定哨兵、`FileDigest` 传后校验、接收端 512 MiB 剩余空间保护与 host 接收目录 16 GiB 配额没有破坏基础双向文件传输。

准备：`receive/` 空目录、`share/shared-report.bin` 500035 字节、`upload-src.bin` 800033 字节、`download/` 空目录；host 加 `--receive-quota-gb 16`。命令与 3.11 相同（relay 18765），使用最新构建的 `aurora-relay`、`aurora-host`、`aurora-smoke`。

结果：

```text
file offer id=1 name=shared-report.bin size=500035 sha256=pending
file upload name=upload-src.bin bytes=800033 sha256=25f578e9...7f41
file download name=shared-report.bin bytes=500035 sha256=fe287fce...a6dd
smoke_exit=0
upload_sha_match=True
download_sha_match=True
receive_temp_parts=0
elapsed ms=2857
```

说明：offer 不再携带预计算摘要，而是 `sha256=pending`；上传/下载完成后由 `FileDigest` 提供摘要，`saved_sha` 与磁盘文件 SHA-256 一致。`aurora-file` 的 11 个单测覆盖延迟摘要缺失拒绝、错误摘要拒绝、目录配额超限与剩余空间不足；本轮没有用超大文件耗尽真实磁盘来验收配额。

证据文件：

```text
E:\Codex\2026-12-05\f-codex-aurora-desk\work\file-smoke-2026-12-05\smoke.log
E:\Codex\2026-12-05\f-codex-aurora-desk\work\file-smoke-2026-12-05\host.out.log
E:\Codex\2026-12-05\f-codex-aurora-desk\work\file-smoke-2026-12-05\frame.png
```

### 3.13 浏览器 `/app` 协议 v3 自检（2026-12-05）

协议升到 v3 后重建 `aurora_core.wasm`（409332 字节，SHA-256 `1B74489F090E...34DF87`），用 Headless Edge 打开同源 `/app` 并调用 `AuroraCore.selfTest()`：

```text
relay_protocol=3
{"ciphertext":"2402efa4f8f3028c82ea320652be5fb7a095389aef4d5c7d1a9962f4b10dc4d909275ceb",
 "hash":"f63f7294e9257cbc98f317d01322ecf5342a4544c81b90466a6dc3cc36e1dc92",
 "msg1_len":48,"msg2_len":96,"msg3_len":64,"ok":true}
```

该结果证明 WASM 已按 v3 重建并与 Rust 侧固定向量一致；本轮未重新做 `/app` 到真实 host 的完整画面会话，只做协议/WASM 自检。证据：

```text
E:\Codex\2026-12-05\f-codex-aurora-desk\work\browser-self-test\self-test.log
E:\Codex\2026-12-05\f-codex-aurora-desk\work\browser-self-test\relay.out.log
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
- [x] 同一 `seq` 分片的元数据不一致会被拒绝。
- [x] P2P 数据面所有应用消息均经 Noise transport 加密；P2P 握手 prologue 绑定 relay 会话派生的 `session_id`，错误 `session_id` 无法完成握手。
- [x] P2P 的 QUIC 自签证书不是信任锚；测试只证明 Noise 认证，不把 TLS 证书校验写成安全依据。
- [x] relay 与 P2P 双路径按 `(generation, seq, offset)` 去重；旧 generation、重复和乱序分片被丢弃。
- [x] P2P 失败/超时自动回退 relay；回退后 generation 递增，控制面仍走 relay Noise。
- [x] 剪贴板文本空值与超过 12 KiB 的值不会同步。
- [x] relay 有连接级令牌桶、256 KiB WebSocket JSON 消息上限、65,535 字节二进制 payload 密文上限、按房间/按来源 IP 加入尝试限流、单 IP 活跃房间与建房配额、1 host + 1 controller 和房间清理。
- [x] `AURORA_TRUST_PROXY` 默认关闭；仅可信代理后启用，并使用 `X-Real-IP`/`X-Forwarded-For` 最右值。

### 6.2 未覆盖

- [ ] 能区分密码错误的按来源 IP 失败计数和锁定；当前只有加入尝试限流与建房配额。
- [ ] 公网 `wss://` 证书校验运行测试；relay 自身无 TLS 终止。
- [ ] GUI 密码克隆生命周期审计（输入缓冲区已在断开/退出时清零）。
- [ ] 日志全量脱敏检查。
- [x] 文件传输临时文件、长度与 SHA-256 校验、原子改名、延迟摘要、磁盘配额：`aurora-file` 11 个单测 + relay/host/smoke 双向实测。
- [ ] 文件传输跨公网大文件、弱网、断点续传、多文件并发。
- [ ] 跨机剪贴板文本实机同步与远端写入确认（当前默认关闭）。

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
- [x] `cargo test --workspace --offline` 全部通过（22 + 11 + 23 + 19 + 1 + 17 + 30 + 3 = 126）。
- [x] `cargo fmt --all -- --check` 通过。

### 核心闭环

- [x] relay + 真实 host 采集 + controller 本机回环。
- [x] 至少一帧真实 JPEG，尺寸与 `MonitorInfo` 缩放目标一致。
- [x] 鼠标真实移动。
- [x] `ShiftLeft` 真实按下/抬起。
- [x] 错误密码在真实路径被拒绝。
- [x] relay 中断后的完整重连成功路径（Windows 本机 relay 重启实测）。
- [x] UDP rendezvous 双进程打洞（Windows 本机回环，双端 `punch_ok`）。
- [x] relay 内嵌 P2P 的 `/health` 状态字段。
- [x] 三进程 P2P 数据面 smoke：1600×900、多分片、`frame via_p2p=true`、UDP datagram 计数增长。
- [x] 服务端控制台：Chromium/Edge 与 Firefox 真实浏览器渲染、3 秒刷新、窄屏可用、无秘密泄漏。
- [x] 浏览器客户端：Edge 与 Firefox 均收到真实 1600×900 JPEG；Edge 键鼠真实注入、35 秒静置不断线。
- [x] 多客户端：两个 host + 桌面/浏览器两个 controller 并行成功，`/api/status` 为 2/2/2；两个独立 admin 实例同时刷新。
- [x] 文件传输：800033 字节上传 + 500035 字节下载，SHA-256 与源文件一致，无 `.aurora-part-*` 残留。

### GUI

- [x] GUI 真实启动。
- [x] Windows 默认使用 `wgpu` D3D12 后端；旧 AMD OpenGL 驱动 `atio6axx.dll` 崩溃路径不再加载，`AURORA_RENDERER=glow` 回退开关可用。
- [x] 图形初始化失败会弹出日志路径与兼容回退提示；Rust panic 写入独立崩溃日志。
- [x] 单应用三页与双模式入口。
- [x] 被控页接真实 `HostSession`。
- [x] 连接页/被控页截图，密码已遮罩。
- [x] 真实远端帧 PNG 证据。

### 跨平台与未实现项

- [ ] macOS 实机采集、授权与注入。
- [ ] Linux X11 实机采集与注入。
- [ ] Linux Wayland portal。
- [ ] 多显示器实机验收。
- [ ] 跨机剪贴板文本实机验收。
- [ ] 跨公网 NAT 打洞、弱网与 TURN 回退验收。
- [ ] Safari 浏览器实机验收（当前只实测 Chromium 与 Firefox）。
- [x] P2P 屏幕数据面接入（QUIC + Noise + relay 自动回退，本机已验收）。
- [ ] 剪贴板图片、音频、录屏、托盘、自启、权限管理；浏览器端文件传输。
- [ ] 安装包、签名、公证、自动更新。

本项目当前可以描述为“Windows 本机核心闭环已验证的开发版”；不能描述为“生产可用”或“完整支持 macOS/Linux”。
