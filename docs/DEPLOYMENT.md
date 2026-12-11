# Aurora Desk 部署与 TLS

本文给出当前 `0.1.0` 的最小公网部署路径。relay 自身不终止 TLS，必须放在成熟反向代理后面。未完成真实 `wss://` 验收前，只能把本页当作部署说明，不能当作已验收的生产方案。

## 快速部署流程（从零到上线）

下面第 1–6 步把「取得产物 → 启动 relay → TLS 反代 → 管理员登录 → 两端接入」串成一条完整上线路径，第 7 步是发布前验收。拓扑、Caddy/Nginx 配置、UDP rendezvous、Docker 与验收清单的细节见后文对应小节；本文所有命令中的 `desk.example.com`、`<owner>/<repo>` 与实际密码都只是占位符。

### 前置条件

- 一台有公网 IP 的 Linux 服务器（x86_64 或 arm64 均可）和已解析到它的域名 `desk.example.com`；relay 进程只监听回环或私网地址。
- 防火墙放行 `80/443 TCP`（Caddy/ACME 自动申请证书），仅在启用 P2P rendezvous 时放行 `8766 UDP`；relay 明文端口 `8765` 不对公网开放。
- 被控端主机只需要出站 `443/TCP` 就能走 relay 数据面；允许双向 UDP 时才有 P2P 直连的机会。
- relay、host 与 controller 使用同一次 Release 构建的产物；`Hello.version` 与 `Welcome.version` 不匹配时握手会被拒绝，不要混用不同打包版本。

### 第 1 步：取得 relay 产物

| 方式 | 说明 |
| --- | --- |
| Docker 镜像（推荐） | `docker pull ghcr.io/<owner>/<repo>/aurora-relay:latest`；linux/amd64 + linux/arm64 双架构，镜像内置同源 Web 控制台、`/app` 与 `/health` 健康检查，非 root 运行 |
| Release 产物包 | GitHub Actions 手动触发 `Release Build` 后下载 `aurora-server-linux-x64.tar.gz`（arm64/armv7 对应 `-arm64`/`-armv7`），内含 `aurora-relay` 与 `P2P rendezvous（已内置在 aurora-relay 中）`；客户端包只有 `aurora-client`（`host` / `probe` 子命令），ARM 仅有服务端包（附 `aurora-p2p-probe`），产物矩阵见 PACKAGING.md |
| 本地编译 | 改过 `aurora-proto`/`aurora-web-core` 时先重建 WASM，再编译 relay |

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\build-web-core.ps1
cargo build -p aurora-relay --release --offline
```

只把 `aurora-relay` 这单个二进制拷贝到服务器运行目录，不要把 `target` 目录或源码带上服务器。

### 第 2 步：启动 relay

先准备环境文件（权限收紧，不要把密码提交进仓库）：

```ini
# /etc/aurora-desk/relay.env
AURORA_BIND=127.0.0.1:8765
AURORA_MAX_ROOMS=512
AURORA_ADMIN_USERNAME=admin
AURORA_ADMIN_PASSWORD=<至少 12 位，且与 host 配对密码不同>
AURORA_TRUST_PROXY=1
AURORA_P2P_BIND=0.0.0.0:8766
RUST_LOG=aurora_relay=info,warn
```

方式 A：systemd 托管裸二进制（无 Docker 的主机）。

```ini
# /etc/systemd/system/aurora-relay.service
[Unit]
Description=Aurora Desk relay
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
User=aurora
EnvironmentFile=/etc/aurora-desk/relay.env
ExecStart=/opt/aurora-desk/aurora-relay
Restart=on-failure
RestartSec=5
NoNewPrivileges=true
ProtectSystem=strict
ProtectHome=true
LimitNOFILE=65536

[Install]
WantedBy=multi-user.target
```

```bash
sudo useradd --system --home /nonexistent --shell /usr/sbin/nologin aurora
sudo mkdir -p /opt/aurora-desk /etc/aurora-desk
sudo install -m 0755 aurora-relay /opt/aurora-desk/aurora-relay
sudo install -m 0600 relay.env /etc/aurora-desk/relay.env
sudo systemctl daemon-reload
sudo systemctl enable --now aurora-relay
systemctl status aurora-relay
```

方式 B：Docker 容器。

```bash
docker run -d --name aurora-relay --restart unless-stopped \
  --env-file /etc/aurora-desk/relay.env \
  -p 127.0.0.1:8765:8765 \
  -p 8766:8766/udp \
  ghcr.io/<owner>/<repo>/aurora-relay:latest
```

`8766/udp` 仅在启用 P2P 时发布，且必须对双方客户端可达；与反向代理同网络的完整 compose 见下文「Docker 多架构部署」小节。Windows 服务器没有 Docker 时可直接跑 `aurora-relay.exe` 并用任务计划程序或 NSSM 托管开机自启。

relay 全部环境变量（同一份适用于裸二进制与容器）：

| 变量 | 默认 | 说明 |
| --- | --- | --- |
| `AURORA_BIND` | `0.0.0.0:8765` | 默认监听所有网卡，便于局域网客户端按 IP 直连；公网部署应显式改为 `127.0.0.1:8765` 并只经反向代理暴露 |
| `AURORA_MAX_ROOMS` | `512` | 活跃房间上限 |
| `AURORA_ADMIN_USERNAME` | `admin` | 管理员账号，1–64 字符 |
| `AURORA_ADMIN_PASSWORD` | 未设置 | 12–128 字符；未设置时 `/admin` 登录禁用、受保护接口全部拒绝 |
| `AURORA_TRUST_PROXY` | 未设置 | 仅在 `8765` 只接受可信反向代理访问时置 `1`；启用后按 `X-Real-IP`/`X-Forwarded-For` 限流，`X-Forwarded-Proto: https` 会给管理员 Cookie 加 `Secure` |
| `AURORA_RELAY_RATE_LIMIT_BPS` | `16777216`（16 MiB/s） | 单连接按字节限流速率 |
| `AURORA_RELAY_RATE_BURST_BYTES` | `25165824`（24 MiB） | 单连接突发额度 |
| `AURORA_ALLOWED_ORIGINS` | 空 | 额外允许的跨源 WebSocket Origin，逗号分隔；同源与不带 Origin 的桌面客户端始终允许 |
| `AURORA_P2P_BIND` | 未设置 | 设为 `0.0.0.0:8766` 时同进程启动 UDP rendezvous；不需要 P2P 就保持未设置 |
| `AURORA_P2P_MAX_ROOMS` | `1024` | 打洞房间上限 |
| `AURORA_P2P_ROOM_TTL_SECS` | `120` | 打洞房间过期秒数 |
| `RUST_LOG` | `aurora_relay=info,warn` | 日志过滤（独立 `P2P rendezvous（已内置在 aurora-relay 中）` 默认 `aurora_p2p=info,warn`） |

启动后先确认端口归属：公网部署时 `8765` 应只有回环/私网监听；默认 `0.0.0.0:8765` 只适合可信局域网。UDP 在需要 P2P 时才存在。

### 第 3 步：TLS 反向代理

relay 自身不终止 TLS。按下文 Caddy（自动证书，推荐）或 Nginx 小节把 `desk.example.com` 的 `443` 转发到 relay，必须透传 WebSocket Upgrade，`/ws` 的读超时至少 3600 秒（见 Nginx 小节）。放行端口：

```bash
sudo ufw allow 80/tcp
sudo ufw allow 443/tcp
sudo ufw allow 8766/udp   # 仅启用 P2P rendezvous 时
```

完成后 `https://desk.example.com/health` 应返回 200。Docker compose 场景中反代 upstream 是服务名 `aurora-relay:8765`，不是宿主机回环地址，见下文 compose 示例。

### 第 4 步：健康检查与管理员登录

```bash
curl -s https://desk.example.com/health
curl -s https://desk.example.com/api/status
```

浏览器打开 `https://desk.example.com/admin`，用 `AURORA_ADMIN_USERNAME`/`AURORA_ADMIN_PASSWORD` 登录。能看到 host 上线、完整会话码与在线成员即说明链路正常。管理员密码与控制台路由的边界见下文「Web 控制台与浏览器客户端」小节；它与 host 配对密码是两套独立秘密，不可复用。

### 第 5 步：被控端接入 host

在被控机器上二选一。GUI：解压 `aurora-client-windows-x64.zip` 运行 `aurora-client.exe`，在「设置」页填 relay `wss://desk.example.com`（P2P 地址与文件传输目录可选），切到「允许被控」点「启动被控」。headless CLI：

```powershell
'<配对密码>' | .\aurora-client.exe host --relay wss://desk.example.com `
  --password-stdin --quality 72 --max-width 1600 --fps 20 `
  --p2p <P2P服务IP:8766> `
  --receive-dir D:\AuroraDesk\receive --share-dir D:\AuroraDesk\share
```

`--p2p`、`--receive-dir`/`--share-dir` 都可省略（省略即纯 relay 数据面、文件传输关闭）。把 host 输出的会话码与配对密码通过可信渠道交给控制方；完整密码只在 `--show-password` 或安全传参时可见，不要贴进公开日志。

### 第 6 步：主控端接入 controller

- 桌面客户端：控制端 `aurora-client.exe` 在「设置」页填 `wss://desk.example.com`（可选 P2P 地址），「连接远程」输入会话码与密码。
- 浏览器：`https://desk.example.com/app` 填 relay、会话码、密码，或从 `/admin` 控制台「接管此会话」一键交接。浏览器客户端只走 relay 数据面，不使用 P2P。

### 第 7 步：发布前验收

按文末「验收清单」逐项执行，重点是：真实 `wss://` Noise 握手、错误密码拒绝、断线重连、管理员登录与 `/app` 接管、日志无秘密泄漏。要对外承诺 P2P 可用，还必须在两台不同网络的主机上运行 `aurora-p2p-probe` 与 `aurora-smoke --p2p --require-p2p` 并看到 `frame via_p2p=true`；否则只能按「P2P 失败自动回退 relay」声明。

## 1. 拓扑

```text
Controller ── wss://desk.example.com/ws ──┐
                                          ├─ Caddy/Nginx（TLS 终止）── 127.0.0.1:8765 ── aurora-relay
Host       ── wss://desk.example.com/ws ──┘

Browser Controller ── https://desk.example.com/app + wss://desk.example.com/ws
                      （页面/WASM 与 WebSocket 均由同一个 relay 同源提供）

Controller ── UDP 公网:8766 ──┐
                              ├─ P2P rendezvous（已内置在 aurora-relay 中）（或 relay 内嵌 AURORA_P2P_BIND）
Host       ── UDP 公网:8766 ──┘

Controller ══ QUIC over punched UDP（随机源端口，P2P 优先）══ Host
          └─ 失败/超时自动回退 wss:// relay（控制面始终走 relay）
```

- 公网拓扑中 relay 只监听回环地址：`AURORA_BIND=127.0.0.1:8765`（内置默认是 `0.0.0.0:8765`，便于局域网直连，公网部署必须显式覆盖）。
- 反向代理监听公网 `443`，负责证书、HTTP/2、WebSocket Upgrade 和基础限速。
- controller 与 host 都配置 `wss://desk.example.com`（不带 `/ws`；客户端会规范化为 `/ws`）。
- `/health` 可用于存活检查，但不要暴露房间码或密钥。
- UDP `8766` 是可选 P2P rendezvous 服务，只交换打洞地址。双方配置 P2P 服务时，打洞成功后的屏幕帧会走 QUIC over UDP（点对点随机源端口）；控制消息始终走 `wss://` relay。P2P 失败、超时或弱网不可用时自动回退 relay。
- P2P 的 QUIC TLS 使用仓库内置静态自签证书；该证书**不是信任锚**，客户端明确跳过证书校验，真正的认证与机密性来自内层 Noise。不要把 P2P 说成“证书校验通过”。

## 2. Caddy

```caddyfile
desk.example.com {
    encode zstd gzip

    @aurora_ws {
        path /ws
    }

    reverse_proxy @aurora_ws 127.0.0.1:8765
    reverse_proxy 127.0.0.1:8765
}
```

Caddy 会自动申请并续期证书，并透传 WebSocket Upgrade。若使用 Cloudflare 等 CDN，确认其允许 WebSocket 并正确设置空闲超时。

## 3. Nginx

```nginx
map $http_upgrade $connection_upgrade {
    default upgrade;
    ''      close;
}

server {
    listen 443 ssl http2;
    server_name desk.example.com;

    ssl_certificate     /etc/letsencrypt/live/desk.example.com/fullchain.pem;
    ssl_certificate_key /etc/letsencrypt/live/desk.example.com/privkey.pem;

    client_max_body_size 2m;

    location / {
        proxy_pass http://127.0.0.1:8765;
        proxy_http_version 1.1;
        proxy_set_header Host $host;
        proxy_set_header X-Real-IP $remote_addr;
        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
        proxy_set_header X-Forwarded-Proto $scheme;
        proxy_set_header Upgrade $http_upgrade;
        proxy_set_header Connection $connection_upgrade;
        proxy_read_timeout 3600s;
        proxy_send_timeout 3600s;
    }
}
```

`proxy_read_timeout` 必须覆盖 relay 的 120 秒无消息超时和长时空闲；否则反向代理会先断开 WebSocket。

## 4. 启动 relay

```powershell
$env:AURORA_BIND = '127.0.0.1:8765'
$env:AURORA_MAX_ROOMS = '512'
$env:AURORA_ADMIN_USERNAME = 'admin'
$env:AURORA_ADMIN_PASSWORD = '<至少 12 位的管理员密码>'
# 可选：同进程启动 UDP rendezvous；不需要 P2P 时整行删除
$env:AURORA_P2P_BIND = '0.0.0.0:8766'
$env:AURORA_P2P_MAX_ROOMS = '1024'
$env:AURORA_P2P_ROOM_TTL_SECS = '120'
# 仅当 8765 只接受可信反向代理访问时才启用
$env:AURORA_TRUST_PROXY = '1'
$env:RUST_LOG = 'aurora_relay=info,warn'
cargo run -p aurora-relay --release --offline
```

`AURORA_ADMIN_PASSWORD` 未设置时 `/admin` 只显示“管理员登录未配置”，受保护接口全部拒绝。管理员密码用于登录控制台，不是 host 配对密码；两者必须不同。反向代理启用 `AURORA_TRUST_PROXY=1` 时，relay 使用 `X-Real-IP`/`X-Forwarded-For` 做限流，并用 `X-Forwarded-Proto: https` 给管理员 Cookie 加 `Secure`。不要在没有可信代理保护时启用该开关。

确认只监听回环：

```powershell
Get-NetTCPConnection -LocalPort 8765 -State Listen |
  Select-Object LocalAddress, LocalPort, OwningProcess
```

## 5. UDP rendezvous / P2P 数据面

两种启动方式，任选其一：

1. relay 内嵌：按上一节设置 `AURORA_P2P_BIND=0.0.0.0:8766`，relay 日志会出现 `Aurora P2P rendezvous listening`，`/health` 会出现 `p2p` 字段。
2. （P2P 已默认内置于 aurora-relay，无需独立启动）：

```powershell
$env:AURORA_P2P_BIND = '0.0.0.0:8766'
$env:AURORA_P2P_MAX_ROOMS = '1024'
$env:AURORA_P2P_ROOM_TTL_SECS = '120'
cargo run -p aurora-p2p --bin P2P rendezvous（已内置在 aurora-relay 中） --release --offline
```

防火墙需要放行 **UDP 8766**（或自定义端口）用于 rendezvous；打洞后的 QUIC 数据流使用双方 peer 的临时 UDP 源端口，而不是固定 8766，因此两端主机防火墙/nat 设备必须允许出站 UDP 和返回流量。服务端会向探测方回复其公网 UDP endpoint 与同房间 peer 地址，不转发屏幕内容；同一端口也回答基础 STUN Binding 请求，但它不是 TURN，不能保证对称 NAT 可直连。跨公网使用前至少用两台不同网络的机器运行 `aurora-p2p-probe` 和 `aurora-smoke --p2p --require-p2p` 验收。

P2P 数据面只有在打洞、QUIC 握手和内层 Noise 都成功后才启用；任一步失败、5 秒无有效 P2P 数据或 host 4 秒无 ACK 都会自动回退 relay，不会出现“打洞成功后明文降级”。回退由 generation 递增和客户端 `FrameGate` 去重，relay 与 P2P 不会重复注入同一帧。对称 NAT、企业防火墙或弱网可能完全无法直连，此时 relay 是唯一可用路径。

验证健康状态：

```powershell
Invoke-RestMethod http://127.0.0.1:8765/health
```

### 5.1 文件传输目录

桌面 GUI 默认开启文件传输（可在「共享选项」中关闭）；headless host 需要在启动时显式配置目录：

```powershell
.\aurora-client.exe host --relay wss://desk.example.com --password-file <密码文件> `
  --receive-dir D:\AuroraDesk\receive `
  --share-dir D:\AuroraDesk\share `
  --receive-quota-gb 16
```

- `--receive-dir`：controller 上传文件写入此目录；host 会自动创建目录、拒绝路径穿越/保留名/符号链接目标，先写 `.aurora-part-*` 临时文件，校验长度和 SHA-256 后原子改名。接收前检查目标卷至少保留 512 MiB；`--receive-quota-gb`（默认 16，0 为不限）限制该目录普通文件总量，包含进行中的临时文件。
- `--share-dir`：host 在会话建立时只读取该目录顶层普通文件元数据（跳过目录和符号链接，最多 16 个，单文件 ≤ 4 GiB）并向 controller 发送不含预哈希的 `FileOffer`；实际传输时才按 60 KiB 分片读取并计算摘要，不会因大文件预哈希卡住首帧。没有任意路径浏览接口。
- 两个目录都应为专用最小权限目录，不要指向系统目录、用户主目录根或包含敏感文件的目录；建议单独磁盘配额和备份策略。
- relay 不存储文件内容，也不感知文件名；文件块经现有 Noise 会话加密后只作为密文转发。浏览器 `/app` 不支持文件传输，只有桌面客户端可用。
- 单文件上限 4 GiB，分片 60 KiB；同一个会话同一时刻最多一个上传和一个下载；没有断点续传。跨公网大文件与弱网需要单独验收。

## 6. Web 控制台与浏览器客户端

`aurora-relay` 内置同源 Web 资源，部署时不需要额外的静态站点、Node 进程或外部 CDN：

| 路径 | 说明 |
| --- | --- |
| `https://desk.example.com/`、`/admin` | 管理员登录；登录后显示在线 host/controller、完整会话码、来源 IP 与连接时长，并可直接发起浏览器远控 |
| `https://desk.example.com/app` | 浏览器 controller |
| `https://desk.example.com/api/status` | 公共聚合状态 JSON，不含会话码或成员详情 |
| `https://desk.example.com/api/admin/session`、`/api/admin/login`、`/api/admin/logout`、`/api/admin/overview` | 管理员会话与受保护在线成员接口 |
| `https://desk.example.com/assets/app.css`、`admin.js`、`app.js`、`aurora_core.wasm` | 内嵌静态资源 |

反向代理必须把 `/`、`/admin`、`/app`、`/assets/*`、`/api/*`、`/health` 和 `/ws` 都转发到同一个 `aurora-relay`。不要另设静态文件服务器，否则浏览器无法保证 WASM 与 relay 同源，且 WebSocket 相对地址会失效。

浏览器客户端的安全边界：

- 管理员登录使用 30 分钟滑动的 HttpOnly / SameSite=Strict Cookie；连续轮询会刷新 Cookie 与 idle 时间。登录尝试按来源 IP 限制为 5 分钟 8 次。默认用户名 `admin` 可用 `AURORA_ADMIN_USERNAME` 修改。
- 管理员必须先登录才能看到完整会话码和成员 IP；公开 `/api/status` 仍只返回聚合计数。管理员可见信息不包括密码、PSK、密钥、设备名、画面或输入。
- 从管理员页面发起远控时，host 配对密码通过同标签页的 `sessionStorage` 一次性交接给 `/app`，60 秒内有效且读取后立即删除；不会进入 URL、referrer 或 relay JSON。
- 密码只在浏览器内进入 WASM 的 Argon2id，不进 relay JSON；relay 只看到 Noise 密文。
- 页面和 WASM 由 relay 同源提供，被攻陷的 relay 可以返回恶意 JS/WASM；Noise 保护传输内容，但不能阻止前端代码投毒。生产部署应限制 relay 主机访问、使用 HTTPS、保护发布产物。
- 浏览器当前只支持 relay 数据面，不支持 P2P、剪贴板、文件传输和显示器选择；使用更新后的 host 和 relay 时，同一会话最多 4 个客户端同时连接，其中 1 个可控制，其他只读观看。桌面和浏览器客户端可以混用。
- 已实测 Chromium（Chrome/Edge）与 Firefox 161.0.1；Safari 未实机验收。不要宣传未验证的浏览器兼容性。

WASM 资源已随仓库提供，正常部署直接用 `cargo build -p aurora-relay --release --offline` 即可。修改 `aurora-proto`/`aurora-web-core` 后必须先重建 WASM：

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\build-web-core.ps1
cargo build -p aurora-relay --release --offline
```

## 7. 客户端与 host

```text
relay: wss://desk.example.com
```

GUI 在「设置」页填写 relay 地址、可选 P2P 服务地址（`IP:PORT`，留空则纯 relay）以及文件传输开关/接收与共享目录；host CLI 使用 `--relay wss://desk.example.com --p2p <P2P服务IP:PORT> --receive-dir <目录> --share-dir <目录>`。客户端会拒绝非 `ws://`/`wss://` 的 relay 协议，并使用 `rustls-tls-webpki-roots` 校验证书链与主机名。P2P 的 QUIC TLS 证书不参与身份认证，不能把浏览器/操作系统 PKI 策略套到 P2P 上。

## 8. 防火墙与代理边界

- 不要把 `8765` 直接暴露到公网，即使临时也不要用 `ws://` 明文。
- 反向代理层应限制连接数、请求体大小、WebSocket 消息大小和握手超时。
- relay 默认看到的是反向代理地址。要让按来源 IP 的加入/建房限流生效，必须设置 `AURORA_TRUST_PROXY=1`，并保证 8765 只能被可信代理访问；Nginx 配置已设置 `X-Real-IP $remote_addr`，relay 会优先使用它。不能让客户端绕过代理直连 relay，也不能信任客户端自带的转发头。
- 反向代理本身仍应配置连接数、请求体、WebSocket 消息大小和握手超时限制；relay 的 IP 限流不是完整的 DDoS 防护。
- 公网使用前至少完成一次真实 `wss://` 握手、错误证书拒绝和断线重连验收。
- UDP `8766` 只应暴露 rendezvous 服务，不要在该端口上发送明文数据；若不需要 P2P，关闭该端口和 `AURORA_P2P_BIND`。
- 打洞后的 QUIC 数据流是点对点 UDP，需要双方防火墙允许出站/返回；企业网络若只允许 443/TCP，会直接回退 relay，这是预期行为。
- UDP rendezvous 没有 TLS；QUIC 自签证书也不是信任锚。真正的 P2P 身份认证与数据机密性依赖内层 Noise，relay 的 `wss://` 证书校验不能被关闭。
- 跨公网真实 NAT/弱网尚未验收；部署时不要把本机回环 smoke 结果当作公网直连承诺。对称 NAT 没有 TURN 时只能回退 relay。

## 9. Docker 多架构部署（relay）

仓库提供 `docker/Dockerfile`，构建产物是含内置 Web 控制台与 `/app` 的
`aurora-relay` 镜像。CI release job 会推送双架构镜像
`ghcr.io/<owner>/<repo>/aurora-relay:latest`（linux/amd64 + linux/arm64），
并把 OCI 归档作为 artifact 一并发布；amd64 服务器与 arm64 NAS/盒子都能直接 pull。

```bash
docker run -d --name aurora-relay --restart unless-stopped \
  -p 127.0.0.1:8765:8765 \
  -e AURORA_MAX_ROOMS=512 \
  -e AURORA_ADMIN_PASSWORD='<至少 12 位的管理员密码>' \
  ghcr.io/<owner>/<repo>/aurora-relay:latest
```

- 镜像内 `AURORA_BIND` 默认 `0.0.0.0:8765`；示例只把端口绑定到宿主回环，
  公网流量仍必须经过 Caddy/Nginx 的 `wss://` 反向代理。
- 需要 P2P rendezvous 时再加 `-e AURORA_P2P_BIND=0.0.0.0:8766` 并放行
  `-p <公网或私网接口>:8766:8766/udp`；不需要 P2P 就不要发布 UDP。
- 镜像带 `/health` 健康检查、非 root 运行；升级时先在旧容器旁起新容器验证
  `wss://` 后再切流量，relay 重启期间 host/client 会自动退避重连。
- 可选 compose（与反向代理同网段）：

```yaml
services:
  aurora-relay:
    image: ghcr.io/<owner>/<repo>/aurora-relay:latest
    restart: unless-stopped
    ports:
      - "127.0.0.1:8765:8765"
    environment:
      AURORA_MAX_ROOMS: "512"
      AURORA_ADMIN_PASSWORD: "${AURORA_ADMIN_PASSWORD}"
```

## 10. 验收清单

- [ ] 证书链、主机名与到期时间正确。
- [ ] `wss://` 下 host 创建房间、controller 加入、Noise 握手成功。
- [ ] 反向代理不缓存 WebSocket 帧、不压缩密文。
- [ ] relay 端口仅监听回环或私网。
- [ ] UDP `8766` 仅在需要时放行，且 `aurora-p2p-probe` 双端返回 `punch_ok`。
- [ ] 两台不同网络的真实主机完成 P2P smoke，日志出现 `P2P data path active`、`p2p_udp_datagrams_*` 增长和 `frame via_p2p=true`；否则只能声明 relay 回退可用。
- [ ] P2P 失败/超时后回退 relay 验证：关闭 P2P 服务或阻断 UDP，帧仍在 relay 路径持续到达，且 `fallback_reason` 非空。
- [ ] 明确记录 QUIC 自签证书不是信任锚，P2P 认证只依赖 Noise；不把跳过证书校验的客户端实现宣传成 PKI 校验。
- [ ] 错误密码被拒绝，日志不包含密码、PSK 或剪贴板内容。
- [x] 断线后 host/client 能按退避策略重连成功（Windows 本机 relay 重启实测；公网/弱网待验收）。
- [x] 同源 `/admin` 在 Chromium 与 Firefox 中渲染、3 秒刷新、无秘密泄漏（Windows 本机实测）。
- [x] 管理员登录后能看到在线 host、完整会话码与成员角色；未登录请求 `/api/admin/overview` 返回 401。
- [x] 管理员在 `/admin` 输入被控端密码后可由 `/app` 收到真实帧，`/api/admin/overview` 显示 1 host + 1 controller。
- [x] 同源 `/app` 在 Chromium 与 Firefox 中完成 WASM Noise 握手并收到真实 JPEG 帧（Windows 本机实测）。
- [ ] 公网 HTTPS/WSS 下浏览器控制台与 `/app` 的真实反向代理验收。
