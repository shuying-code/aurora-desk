#!/usr/bin/env bash
# 在 Linux CI 容器内构建并打包 Linux x64 二进制（同样适用于 qemu 模拟的
# arm64 / armv7 容器）。用法：
#   bash scripts/ci-build-linux.sh [包名]
# 包名默认携带架构信息，例如 aurora-desk-linux-arm64。
set -euo pipefail

pkg="${1:-aurora-desk-linux-$(uname -m)}"

# ARM（SBC/NAS/电视盒子）是无头 host/relay 设备，GUI 主控端 aurora-client 在
# 这些设备上不是首选使用方式，却会引入 eframe/egui/glow/winit/gtk3 一整套重依赖，
# 是 QEMU 模拟编译耗时的大头。arm 包默认跳过它，只保留 host + relay + p2p。
# 设置 AURORA_BUILD_CLIENT=1 可强制包含（例如带显示器的树莓派做薄客户端）。
skip_client=0
case "$pkg" in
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
    -p aurora-host --bin aurora-host \
    -p aurora-relay --bin aurora-relay \
    -p aurora-p2p --bin aurora-p2p-server --bin aurora-p2p-probe
fi

mkdir -p "dist/$pkg"
if [ "$skip_client" = "0" ]; then
  cp target/release/aurora-client "dist/$pkg/"
fi
cp target/release/aurora-host "dist/$pkg/"
cp target/release/aurora-relay "dist/$pkg/"
cp target/release/aurora-p2p-server "dist/$pkg/"
cp target/release/aurora-p2p-probe "dist/$pkg/"
chmod +x "dist/$pkg"/*
cp README.md "dist/$pkg/"
cp -R docs "dist/$pkg/docs"
tar -czf "dist/$pkg.tar.gz" -C dist "$pkg"

echo "packaged: dist/$pkg.tar.gz"
