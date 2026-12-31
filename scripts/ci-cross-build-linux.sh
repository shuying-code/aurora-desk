#!/usr/bin/env bash
# 在 x64 runner 上交叉编译并打包 Linux ARM 二进制（aarch64 / armv7），替代
# 慢 10~20 倍的 QEMU 模拟编译。用法：
#   bash scripts/ci-cross-build-linux.sh <target> <包名>
#   <target> = aarch64-unknown-linux-gnu | armv7-unknown-linux-gnueabihf（中文说明）
#
# 产物为服务端单程序包：aurora-server（内嵌 Web 控制台/浏览器客户端/P2P rendezvous/probe 子命令）。
# 包名建议传入 aurora-server-linux-arm64 / aurora-server-linux-armv7。
set -euo pipefail # 设置 Shell 运行选项

target="${1:?target triple required}" # 变量赋值 target
pkg="${2:?package name required}" # 变量赋值 pkg

case "$target" in # 分支匹配
  aarch64-unknown-linux-gnu) # 执行命令
    gcc_pkg="gcc-aarch64-linux-gnu" # 变量赋值 gcc_pkg
    libc_pkg="libc6-dev-arm64-cross" # 变量赋值 libc_pkg
    linker="aarch64-linux-gnu-gcc" # 变量赋值 linker
    ;; # 执行命令
  armv7-unknown-linux-gnueabihf) # 执行命令
    gcc_pkg="gcc-arm-linux-gnueabihf" # 变量赋值 gcc_pkg
    libc_pkg="libc6-dev-armhf-cross" # 变量赋值 libc_pkg
    linker="arm-linux-gnueabihf-gcc" # 变量赋值 linker
    ;; # 执行命令
  *) # 执行命令
    echo "unsupported target: $target" >&2 # 输出日志信息
    exit 1 # 退出脚本并返回状态码
    ;; # 执行命令
esac # 结束控制块

export DEBIAN_FRONTEND=noninteractive # 导出环境变量
APT="apt-get" # 变量赋值 APT
if [ "$(id -u)" -ne 0 ]; then # 条件判断
  APT="sudo apt-get" # 变量赋值 APT
fi # 结束控制块

# 交叉编译器 + 交叉 libc 头文件：gcc 作为链接器，libc6-dev-*-cross 提供
# ring 等内嵌 C 代码编译所需的 <bits/libc-header-start.h> 等目标架构头文件
$APT update # 执行命令
$APT install -y --no-install-recommends "$gcc_pkg" "$libc_pkg" pkg-config # 执行命令

rustup target add "$target" # 执行命令

# 交叉链接器与 C 编译器：cc-rs 与 build.rs 据此找到交叉工具链
case "$target" in # 分支匹配
  aarch64-unknown-linux-gnu) # 执行命令
    export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER="$linker" # 导出环境变量
    export CC_aarch64_unknown_linux_gnu="$linker" # 导出环境变量
    ;; # 执行命令
  armv7-unknown-linux-gnueabihf) # 执行命令
    export CARGO_TARGET_ARMV7_UNKNOWN_LINUX_GNUEABIHF_LINKER="$linker" # 导出环境变量
    export CC_armv7_unknown_linux_gnueabihf="$linker" # 导出环境变量
    ;; # 执行命令
esac # 结束控制块

# 服务端内嵌最新的 aurora-core WASM，先重建再编译，避免打包过期的浏览器客户端
rustup target add wasm32-unknown-unknown # 执行命令
cargo build -p aurora-web-core --target wasm32-unknown-unknown --release # 执行 Cargo 构建命令
cp target/wasm32-unknown-unknown/release/aurora_web_core.wasm aurora-server/assets/aurora_core.wasm # 复制文件

# 编译单个服务端二进制 aurora-server（已内嵌 P2P rendezvous 与 probe 子命令）
cargo build --release --target "$target" \
  -p aurora-server --bin aurora-server # 执行命令

mkdir -p "dist/$pkg" # 创建目录
cp "target/$target/release/aurora-server" "dist/$pkg/" # 复制文件
chmod +x "dist/$pkg"/* # 修改文件权限
cp README.md "dist/$pkg/" # 复制文件
cp -R docs "dist/$pkg/docs" # 复制文件
tar -czf "dist/$pkg.tar.gz" -C dist "$pkg" # 执行命令

echo "packaged: dist/$pkg.tar.gz" # 输出日志信息
