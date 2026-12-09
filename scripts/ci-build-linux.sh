#!/usr/bin/env bash
# 在 Linux CI 容器内构建并打包 Linux x64 二进制（同样适用于 qemu 模拟的
# arm64 / armv7 容器）。用法：
#   bash scripts/ci-build-linux.sh [包名]
# 包名默认携带架构信息，例如 aurora-desk-linux-arm64。
set -euo pipefail

pkg="${1:-aurora-desk-linux-$(uname -m)}"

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

cargo build --release -p aurora-host --bin aurora-host
cargo build --release -p aurora-relay --bin aurora-relay
cargo build --release -p aurora-client --bin aurora-client
cargo build --release -p aurora-p2p --bin aurora-p2p-server --bin aurora-p2p-probe

mkdir -p "dist/$pkg"
cp target/release/aurora-client "dist/$pkg/"
cp target/release/aurora-host "dist/$pkg/"
cp target/release/aurora-relay "dist/$pkg/"
cp target/release/aurora-p2p-server "dist/$pkg/"
cp target/release/aurora-p2p-probe "dist/$pkg/"
chmod +x "dist/$pkg"/*
cp README.md "dist/$pkg/"
cp -R docs "dist/$pkg/docs"
tar -czf "dist/$pkg.tar.gz" -C dist "$pkg"

echo "packaged: dist/$pkg.tar.gz"
