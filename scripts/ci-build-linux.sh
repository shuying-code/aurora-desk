#!/usr/bin/env bash
# 在 Linux CI 容器内构建并打包 Linux x64 二进制（同样适用于 qemu 模拟的
# arm64 / armv7 容器）。用法：
#   bash scripts/ci-build-linux.sh [包名]
# 包名默认携带架构信息，例如 aurora-desk-linux-arm64。
set -euo pipefail

pkg="${1:-aurora-desk-linux-$(uname -m)}"

export DEBIAN_FRONTEND=noninteractive
apt-get update
apt-get install -y --no-install-recommends \
    ca-certificates \
    pkg-config \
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
    libxinerama-dev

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
