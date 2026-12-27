# aurora-common（公共基础包）

Aurora Desk 的公共基础依赖包（对应 Java 工程中的 `aurora-common.jar`），供平级独立项目 `aurora-client` 和 `aurora-server` 直接通过本地路径依赖引入：

```toml
aurora-common = { path = "../aurora-common" }
```

## Java 分层目录结构

```text
aurora-common/
├── Cargo.toml
├── certs/                            # P2P QUIC 传输层自签 TLS 证书（认证锚点为内层 Noise_XXpsk3）
└── src/
    ├── lib.rs                        # 门面导出（提供顶层、proto 与 p2p 门面）
    ├── config/
    │   ├── mod.rs
    │   ├── protocol_config.rs        # 线协议/加密/帧/文件/剪贴板核心常量配置
    │   └── p2p_config.rs             # P2P 端口、超时与端点推导配置（feature = "p2p"）
    ├── model/
    │   ├── mod.rs
    │   ├── error.rs                  # ProtoError 错误枚举
    │   ├── protocol_dto.rs           # 协议报文与领域 DTO（Role、ControlMessage、HostMessage 等）
    │   └── p2p_model.rs              # P2P 探测与统计 DTO（feature = "p2p"）
    ├── protocol/
    │   ├── mod.rs
    │   ├── codec.rs                  # 编解码、MessageWire trait、帧/剪贴板图片分片重组与安全文件名
    │   └── crypto.rs                 # 会话码/密码生成校验、Argon2id PSK 派生、Noise_XXpsk3 握手
    └── p2p/                          # 可选 P2P 能力（默认开启；WASM 端通过 default-features = false 关闭）
        ├── mod.rs
        ├── service/
        │   ├── probe_service.rs      # P2P 连通性探测服务
        │   └── punch_service.rs      # 并发双向多候选 UDP 打洞引擎（PunchEngine）
        └── transport/
            ├── rendezvous_client.rs  # P2P 会合信令客户端
            ├── rendezvous_server.rs  # P2P 会合信令与 STUN 反射服务端
            └── quic_transport.rs     # QUIC + Noise 双重加密数据通道
```

## 常用命令

```powershell
# 运行全部单元测试（proto + p2p，共 59 项）
cargo test

# 如 E: 盘空间紧张，可指定 Cargo 构建缓存目录
$env:CARGO_TARGET_DIR = "D:\aurora-build-target"
cargo test --offline
```
