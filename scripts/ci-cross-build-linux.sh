#!/usr/bin/env bash
# 在 x64 runner 上交叉编译并打包 Linux ARM 二进制（aarch64 / armv7），替代
# 慢 10~20 倍的 QEMU 模拟编译。用法：
#   bash scripts/ci-cross-build-linux.sh <target> <包名>
#   <target> = aarch64-unknown-linux-gnu | armv7-unknown-linux-gnueabihf
#
# 产物为服务端包（同 ci-build-linux.sh 的 ARM 约定）：aurora-relay +
# aurora-p2p-server + aurora-p2p-probe（纯 Rust + 内嵌 C 的 ring，可干净地
# 交叉编译）。aurora-host 依赖 xcap/enigo（X11/Wayland/pipewire 等系统库），
# 交叉编译这些库成本高且易碎；而 ARM 设备（NAS/电视盒子/服务器）本来就以
# 无头 relay 常驻为主，被控端 host 由 Windows/macOS/Linux x64 承担。
# 包名建议传入 aurora-server-linux-arm64 / aurora-server-linux-armv7。
set -euo pipefail

target="${1:?target triple required}"
pkg="${2:?package name required}"

case "$target" in
  aarch64-unknown-linux-gnu)
    gcc_pkg="gcc-aarch64-linux-gnu"
    libc_pkg="libc6-dev-arm64-cross"
    linker="aarch64-linux-gnu-gcc"
    ;;
  armv7-unknown-linux-gnueabihf)
    gcc_pkg="gcc-arm-linux-gnueabihf"
    libc_pkg="libc6-dev-armhf-cross"
    linker="arm-linux-gnueabihf-gcc"
    ;;
  *)
    echo "unsupported target: $target" >&2
    exit 1
    ;;
esac

export DEBIAN_FRONTEND=noninteractive
APT="apt-get"
if [ "$(id -u)" -ne 0 ]; then
  APT="sudo apt-get"
fi

# 交叉编译器 + 交叉 libc 头文件：gcc 作为链接器，libc6-dev-*-cross 提供
# ring 等内嵌 C 代码编译所需的 <bits/libc-header-start.h> 等目标架构头文件
$APT update
$APT install -y --no-install-recommends "$gcc_pkg" "$libc_pkg" pkg-config

rustup target add "$target"

# 交叉链接器与 C 编译器：cc-rs 与 build.rs 据此找到交叉工具链
case "$target" in
  aarch64-unknown-linux-gnu)
    export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER="$linker"
    export CC_aarch64_unknown_linux_gnu="$linker"
    ;;
  armv7-unknown-linux-gnueabihf)
    export CARGO_TARGET_ARMV7_UNKNOWN_LINUX_GNUEABIHF_LINKER="$linker"
    export CC_armv7_unknown_linux_gnueabihf="$linker"
    ;;
esac

# relay 内嵌最新的 aurora-core WASM，先重建再编译 relay，避免打包过期的浏览器客户端
rustup target add wasm32-unknown-unknown
cargo build -p aurora-web-core --target wasm32-unknown-unknown --release
cp target/wasm32-unknown-unknown/release/aurora_web_core.wasm crates/aurora-relay/assets/aurora_core.wasm

# 单次 cargo build 编译所有二进制，避免逐个 -p 编译时共享依赖被重复编译
cargo build --release --target "$target" \
  -p aurora-relay --bin aurora-relay \
  -p aurora-p2p --bin aurora-p2p-server --bin aurora-p2p-probe

mkdir -p "dist/$pkg"
cp "target/$target/release/aurora-relay" "dist/$pkg/"
cp "target/$target/release/aurora-p2p-server" "dist/$pkg/"
cp "target/$target/release/aurora-p2p-probe" "dist/$pkg/"
chmod +x "dist/$pkg"/*
cp README.md "dist/$pkg/"
cp -R docs "dist/$pkg/docs"
tar -czf "dist/$pkg.tar.gz" -C dist "$pkg"

echo "packaged: dist/$pkg.tar.gz"
