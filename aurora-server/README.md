# aurora-server（服务端独立项目）

Aurora Desk 独立服务端工程，按 Java Spring/Netty 三层架构组织，直接依赖平级公共基础包 `../aurora-common`。
单一二进制产物 `aurora-server` 同时集成：

- WebSocket 加密信令与中继转发服务
- UDP P2P 会合信令（Rendezvous）与 STUN 地址反射服务
- `/admin` Web 管理控制台与 `/api/status` 运行状态接口
- `/app` 内嵌浏览器端 PWA + WASM 客户端（私有子模块 `web-core/`）
- `aurora-server probe` P2P 连通性诊断子命令

## Java 三层架构目录结构

```text
aurora-server/
├── Cargo.toml                        # 主服务端工程（exclude = ["web-core"]）
├── start-server.bat                  # Windows 一键启动脚本
├── assets/                           # 内嵌 Web 控制台、PWA 与 aurora_core.wasm 静态资源
├── docker/
│   ├── Dockerfile                    # 源码多架构构建（需在父目录执行，同时 COPY common/server）
│   └── Dockerfile.release            # CI 发布镜像（复用预编译二进制）
├── scripts/
│   ├── build-web-core.ps1            # 重建浏览器 WASM 协议核心并同步至 assets/
│   ├── build-server.ps1              # 构建 release 二进制并打包 Windows 分发包
│   ├── ci-build-linux.sh             # Linux 原生构建与打包
│   └── ci-cross-build-linux.sh       # Linux ARM64/ARMv7 交叉编译与打包
├── web-core/                         # 浏览器端 WASM 协议核心（依赖 ../../aurora-common，关闭 p2p feature）
└── src/
    ├── main.rs                       # 应用启动入口（Spring Boot Application 角色）
    ├── main_tests.rs                 # 服务端端到端集成测试
    ├── config/
    │   └── server_config.rs          # 环境变量解析、端口与限流配置
    ├── model/
    │   └── relay_model.rs            # 房间/连接领域模型与 HTTP/Admin DTO
    ├── controller/                   # 表现层 / 网络接入层
    │   ├── admin_controller.rs       # 管理员认证、会话与状态 REST 接口
    │   ├── static_controller.rs      # 静态资源、PWA 与安全响应头控制器
    │   └── ws_controller.rs          # WebSocket 接入与热路径无锁转发控制器
    ├── service/                      # 业务逻辑层
    │   ├── relay_service.rs          # 房间状态聚合与转发辅助服务
    │   └── admin_auth_service.rs     # 管理员认证、会话与改密服务
    └── repository/                   # 数据仓储层
        └── room_repository.rs        # 房间 CRUD、IP 限流与过期清理仓储
```

## 常用命令

```powershell
# 运行服务端单元测试（34 项）
cargo test

# 运行浏览器 WASM 核心原生单元测试（5 项）
cargo test --manifest-path web-core/Cargo.toml

# 重建 WASM 并同步到 assets/aurora_core.wasm
powershell -ExecutionPolicy Bypass -File scripts\build-web-core.ps1

# 构建发布二进制并打包 dist\aurora-server-windows-x64.zip
powershell -ExecutionPolicy Bypass -File scripts\build-server.ps1

# 启动服务端 / 诊断 P2P 连通性
.\aurora-server.exe
.\aurora-server.exe probe --help
```

## Docker 构建（从平级目录上级执行）

```bash
cd ..   # 确保当前目录同时包含 aurora-common/ 与 aurora-server/
docker build -t aurora-server -f aurora-server/docker/Dockerfile .
```
