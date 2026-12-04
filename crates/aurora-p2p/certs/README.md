# P2P QUIC 测试证书

`server.der` / `server-key.der` 是 Aurora Desk 内置的静态自签 QUIC TLS 证书。

- 它只用于满足 Quinn/rustls 的 TLS 1.3 握手。
- **它不是信任锚**，客户端明确跳过证书链与主机名校验；不要把这里的行为描述为“证书校验”或 PKI 认证。
- 真正的身份认证、机密性和完整性来自 QUIC 之上的内层 Noise 握手（`Noise_XXpsk3`，prologue 绑定 relay 会话派生的 `session_id`）。
- 私钥随 `include_bytes!` 编译进 `aurora-p2p` 库，不能用于公网 TLS 身份认证，也不应复用到 relay 的 `wss://` 部署。
