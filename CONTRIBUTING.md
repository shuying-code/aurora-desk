# Contributing to Aurora Desk

感谢关注 Aurora Desk！欢迎提交 Bug 报告、功能建议和 Pull Request。

## 仓库结构（11-Member Workspace）

- `crates/aurora-proto`：协议与消息模型（零 tokio、WASM 兼容）
- `crates/aurora-p2p`：UDP rendezvous / STUN 打洞与 QUIC 传输
- `crates/aurora-video` / `crates/aurora-viewer` / `crates/aurora-host` / `crates/aurora-ui`
- `aurora-server/` + `aurora-server/web-core/`：中继服务端与 WASM 浏览器控制端
- `aurora-client/`：桌面客户端（Windows 已实机验收，macOS / Linux 尚待验收）
- `crates/aurora-android/`：Android 控制端动态库

## 开发与验证

```bash
cargo check --workspace
cargo test --workspace
```

## 提交规范

- 提交前请务必脱敏会话码、连接密码、真实公网 IP 与中继地址。
- 请在 PR 中明确标注实际验证过的平台（例如仅 Windows 还是含 Linux/macOS/Web）。
- 请遵守 [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md)。