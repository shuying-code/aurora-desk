# aurora-client（客户端独立项目）

Aurora Desk 独立客户端工程，将原桌面 GUI、被控端（Host）、视频编解码、文件传输、剪贴板同步与双栈网络模块统一收拢，按 Java 三层架构 + 基础设施层组织，直接依赖平级公共基础包 `../aurora-common`。

单一二进制 `aurora-client` 同时承载：

- 控制端桌面 GUI（支持 Windows/Linux/macOS，以及 Android/Android TV `cdylib`）
- `aurora-client host` 被控端服务子命令
- `aurora-client probe` P2P 连通性探测子命令
- Windows 安全桌面 LocalSystem 服务与 UAC 提权输入助手
- 附带 `aurora-smoke` 端到端冒烟测试工具

## Java 三层架构 + 基础设施层目录结构

```text
aurora-client/
├── Cargo.toml                        # 主客户端工程（bin: aurora-client, aurora-smoke; lib: aurora_client_lib）
├── build.rs                          # 内嵌离线 docs/*.md 文档与 Windows 管理员 UAC Manifest
├── android/                          # Android / Android TV 资源与开发签名 keystore
├── docs/                             # 用户手册与架构文档
├── scripts/
│   ├── build-client.ps1              # 构建 release 并打包 Windows 客户端压缩包
│   ├── build-android.ps1             # 构建 Android APK
│   └── ci-build-linux.sh             # Linux 原生构建脚本
└── src/
    ├── main.rs                       # 桌面端应用入口（提权/安全桌面/CLI 分发/GUI 启动）
    ├── lib.rs                        # 库门面导出与 Android `android_main` 入口
    ├── bin/smoke.rs                  # 端到端冒烟测试工具（aurora-smoke）
    ├── config/                       # 配置层
    │   ├── client_config.rs          # 日志与崩溃记录配置
    │   ├── host_config.rs            # 被控端运行配置与 P2P 端点推导
    │   └── video_config.rs           # H.264 编解码参数配置
    ├── model/                        # 数据模型层
    │   ├── video_model.rs            # GPU 设备与编解码后端 DTO
    │   └── clipboard_model.rs        # 剪贴板位图与事件 DTO
    ├── controller/                   # 表现层 / 交互接入层
    │   ├── cli_controller.rs         # `host` / `probe` CLI 控制器
    │   ├── gui/                      # 主窗口控制器 (AuroraApp)、输入映射、主题与 UI 组件
    │   └── background/               # 后台驻留、本地 Web 控制面板、热键、托盘与自启动
    ├── service/                      # 业务逻辑层
    │   ├── controller_service.rs     # 控制端远程会话编排服务
    │   ├── file_service.rs           # 文件分片传输、SHA-256 校验与配额服务
    │   ├── clipboard_service.rs      # 跨平台剪贴板同步服务
    │   ├── video_probe_service.rs    # FFmpeg 与硬件编解码能力探测服务
    │   └── host/                     # 被控端业务包（主会话、自适应码率、防爆破、权限、录屏）
    ├── repository/                   # 数据持久化层
    │   └── settings_repository.rs    # 本地配置、最近连接与凭据持久化仓储
    └── infrastructure/               # 基础设施与底层驱动层
        ├── network/                  # IPv4/IPv6 双栈测速选路、最新帧通道、WebSocket 连接器
        ├── video/                    # GPU 检测、wgpu NV12/RGBA 渲染、FFmpeg 管道与编解码器
        ├── cursor/                   # 本地原生硬件光标渲染器
        └── system/                   # 屏幕采集 (WGC/xcap)、脏矩形检测、键鼠注入、UAC 提权与安全桌面
```

## 常用命令

```powershell
# 运行全部单元测试
cargo test

# 构建发布版客户端与冒烟测试工具
cargo build --release --bin aurora-client --bin aurora-smoke

# 打包 Windows 客户端分发包
powershell -ExecutionPolicy Bypass -File scripts\build-client.ps1

# 启动 GUI / 被控端 / 诊断工具
.\aurora-client.exe
.\aurora-client.exe host --help
.\aurora-client.exe probe --help
```
