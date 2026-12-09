#!/usr/bin/env bash
# 在 x64 runner 上交叉编译并打包 Linux ARM 二进制（aarch64 / armv7），替代
# 慢 10~20 倍的 QEMU 模拟编译。用法：
#   bash scripts/ci-cross-build-linux.sh <target> <包名>
#   <target> = aarch64-unknown-linux-gnu | armv7-unknown-linux-gnueabihf
set -euo pipefail

target="${1:?target triple required}"
pkg="${2:?package name required}"

case "$target" in
  aarch64-unknown-linux-gnu)
    deb_arch="arm64"
    gcc_prefix="aarch64-linux-gnu"
    linker="aarch64-linux-gnu-gcc"
    ;;
  armv7-unknown-linux-gnueabihf)
    deb_arch="armhf"
    gcc_prefix="arm-linux-gnueabihf"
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

# 先注册目标架构再更新索引，否则 :arm64/:armhf 包不可见
DPKG="dpkg"
if [ "$(id -u)" -ne 0 ]; then
  DPKG="sudo dpkg"
fi
$DPKG --add-architecture "$deb_arch"
$APT update
$APT install -y --no-install-recommends \
  "gcc-${gcc_prefix}" \
  pkg-config

# aurora-host 在 Linux 上依赖 xcap/enigo，需要这些 X11 开发库；GUI 主控端
# aurora-client 在 ARM 包里已跳过，因此不需要 gtk3/gbm/pipewire 等重依赖。
$APT install -y --no-install-recommends \
  "libxcb1-dev:${deb_arch}" \
  "libx11-dev:${deb_arch}" \
  "libxrandr-dev:${deb_arch}" \
  "libxi-dev:${deb_arch}" \
  "libxext-dev:${deb_arch}" \
  "libxfixes-dev:${deb_arch}" \
  "libxrender-dev:${deb_arch}" \
  "libxinerama-dev:${deb_arch}" \
  "libxdo-dev:${deb_arch}" \
  "libdbus-1-dev:${deb_arch}"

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

# pkg-config 指向目标架构的 .pc 文件，让 xcb/x11/xdo 等 -sys crate 拿到正确的
# -I/-L 路径（multiarch 库装在 /usr/lib/<triplet>/ 下）
export PKG_CONFIG_ALLOW_CROSS=1
export PKG_CONFIG_PATH="/usr/lib/${gcc_prefix}/pkgconfig:/usr/share/pkgconfig"
export PKG_CONFIG_SYSROOT_DIR="/"

# relay 内嵌最新的 aurora-core WASM，先重建再编译 relay，避免打包过期的浏览器客户端
rustup target add wasm32-unknown-unknown
cargo build -p aurora-web-core --target wasm32-unknown-unknown --release
cp target/wasm32-unknown-unknown/release/aurora_web_core.wasm crates/aurora-relay/assets/aurora_core.wasm

# 单次 cargo build 编译所有二进制，避免逐个 -p 编译时共享依赖被重复编译
cargo build --release --target "$target" \
  -p aurora-host --bin aurora-host \
  -p aurora-relay --bin aurora-relay \
  -p aurora-p2p --bin aurora-p2p-server --bin aurora-p2p-probe

mkdir -p "dist/$pkg"
cp "target/$target/release/aurora-host" "dist/$pkg/"
cp "target/$target/release/aurora-relay" "dist/$pkg/"
cp "target/$target/release/aurora-p2p-server" "dist/$pkg/"
cp "target/$target/release/aurora-p2p-probe" "dist/$pkg/"
chmod +x "dist/$pkg"/*
cp README.md "dist/$pkg/"
cp -R docs "dist/$pkg/docs"
tar -czf "dist/$pkg.tar.gz" -C dist "$pkg"

echo "packaged: dist/$pkg.tar.gz"
