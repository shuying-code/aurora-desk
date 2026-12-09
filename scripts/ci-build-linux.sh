#!/usr/bin/env bash
# 在 Linux CI 容器内构建 Linux 二进制，并分「服务端 / 客户端」两个包打包
# （同样适用于 qemu 模拟的 arm64 / armv7 容器）。用法：
#   bash scripts/ci-build-linux.sh [平台后缀]
# 平台后缀默认取 uname -m，例如 linux-x64 / linux-arm64。产物：
#   dist/aurora-server-<平台>.tar.gz   relay + p2p-server（ARM 另附 p2p-probe）
#   dist/aurora-client-<平台>.tar.gz   client + host + p2p-probe（ARM 默认不产出）
set -euo pipefail

base="${1:-linux-$(uname -m)}"
server_pkg="aurora-server-${base}"
client_pkg="aurora-client-${base}"

# ARM（SBC/NAS/电视盒子）是无头 relay 常驻设备，控制端 GUI aurora-client 与
# 被控端 aurora-host 在这些设备上不是首选使用方式，却会引入 eframe/egui/glow/
# winit/gtk3、xcap/enigo 等一整套重系统依赖，是 QEMU 模拟编译耗时的大头。
# arm 包默认跳过它们，只出服务端包。
# 设置 AURORA_BUILD_CLIENT=1 可强制包含（例如带显示器的树莓派做薄客户端）。
skip_client=0
case "$base" in
  *arm64*|*armv7*|*aarch64*) skip_client=1 ;;
esac
if [ "${AURORA_BUILD_CLIENT:-0}" = "1" ]; then
  skip_client=0
fi

export DEBIAN_FRONTEND=noninteractive
# GitHub 托管 runner 上的普通用户对 apt 锁无写权限，需要 sudo；qemu 容器内是 root
APT="apt-get"
if [ "$(id -u)" -ne 0 ]; then
    APT="sudo apt-get"
fi
$APT update
$APT install -y --no-install-recommends \
    ca-certificates \
    pkg-config \
    clang \
    libclang-dev \
    libxcb1-dev \
    libxrandr-dev \
    libdbus-1-dev \
    libpipewire-0.3-dev \
    libgbm-dev \
    libxkbcommon-dev \
    libgtk-3-dev \
    libgl1-mesa-dev \
    libx11-dev \
    libxi-dev \
    libxcursor-dev \
    libxinerama-dev \
    libxdo-dev

# relay 内嵌最新的 aurora-core WASM，先重建再编译 relay，避免打包过期的浏览器客户端
rustup target add wasm32-unknown-unknown
cargo build -p aurora-web-core --target wasm32-unknown-unknown --release
cp target/wasm32-unknown-unknown/release/aurora_web_core.wasm crates/aurora-relay/assets/aurora_core.wasm

# 把所有二进制放进同一次 cargo build：逐个 `-p` 编译会让 Cargo 每次重新解析并统一
# feature，导致 tokio/serde/quinn/aurora-proto 等共享依赖在不同包之间被重复编译。
# 在 QEMU 模拟下，这种重复编译正是 ARM 任务超时（2 小时以上）的主因。
if [ "$skip_client" = "0" ]; then
  cargo build --release \
    -p aurora-host --bin aurora-host \
    -p aurora-relay --bin aurora-relay \
    -p aurora-client --bin aurora-client \
    -p aurora-p2p --bin aurora-p2p-server --bin aurora-p2p-probe
else
  cargo build --release \
    -p aurora-relay --bin aurora-relay \
    -p aurora-p2p --bin aurora-p2p-server --bin aurora-p2p-probe
fi

# 服务端包：relay（内嵌 Web 控制台/浏览器客户端/P2P rendezvous）
# + 独立 UDP 打洞服务 p2p-server。ARM 无客户端包，p2p-probe 一并放进服务端包，
# 便于在无头设备上诊断 NAT 打洞连通性。
mkdir -p "dist/$server_pkg"
cp target/release/aurora-relay "dist/$server_pkg/"
cp target/release/aurora-p2p-server "dist/$server_pkg/"
if [ "$skip_client" = "1" ]; then
  cp target/release/aurora-p2p-probe "dist/$server_pkg/"
fi
chmod +x "dist/$server_pkg"/*
cp README.md "dist/$server_pkg/"
cp -R docs "dist/$server_pkg/docs"
tar -czf "dist/$server_pkg.tar.gz" -C dist "$server_pkg"
echo "packaged: dist/$server_pkg.tar.gz"

# 客户端包：控制端 GUI aurora-client + 被控端 aurora-host + P2P 诊断 aurora-p2p-probe
if [ "$skip_client" = "0" ]; then
  mkdir -p "dist/$client_pkg"
  cp target/release/aurora-client "dist/$client_pkg/"
  cp target/release/aurora-host "dist/$client_pkg/"
  cp target/release/aurora-p2p-probe "dist/$client_pkg/"
  chmod +x "dist/$client_pkg"/*
  cp README.md "dist/$client_pkg/"
  cp -R docs "dist/$client_pkg/docs"
  tar -czf "dist/$client_pkg.tar.gz" -C dist "$client_pkg"
  echo "packaged: dist/$client_pkg.tar.gz"
fi
