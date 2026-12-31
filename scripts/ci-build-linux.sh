#!/usr/bin/env bash
# 在 Linux CI 容器内构建 Linux 二进制，并分「服务端 / 客户端」两个包打包
# （同样适用于 qemu 模拟的 arm64 / armv7 容器）。用法：
#   bash scripts/ci-build-linux.sh [平台后缀]
# 平台后缀默认取 uname -m，例如 linux-x64 / linux-arm64。产物：
#   dist/aurora-server-<平台>.tar.gz   aurora-server（内嵌 Web/P2P rendezvous/probe 子命令）
#   dist/aurora-client-<平台>.tar.gz   aurora-client（host / probe 为子命令；ARM 默认不产出）
set -euo pipefail # 设置 Shell 运行选项

base="${1:-linux-$(uname -m)}" # 变量赋值 base
server_pkg="aurora-server-${base}" # 变量赋值 server_pkg
client_pkg="aurora-client-${base}" # 变量赋值 client_pkg

# ARM（SBC/NAS/电视盒子）是无头 relay 常驻设备，控制端 GUI aurora-client 与
# 被控端 aurora-host 在这些设备上不是首选使用方式，却会引入 eframe/egui/glow/
# winit/gtk3、xcap/enigo 等一整套重系统依赖，是 QEMU 模拟编译耗时的大头。
# arm 包默认跳过它们，只出服务端包。
# 设置 AURORA_BUILD_CLIENT=1 可强制包含（例如带显示器的树莓派做薄客户端）。
skip_client=0 # 变量赋值 skip_client
case "$base" in # 分支匹配
  *arm64*|*armv7*|*aarch64*) skip_client=1 ;; # 执行命令
esac # 结束控制块
if [ "${AURORA_BUILD_CLIENT:-0}" = "1" ]; then # 条件判断
  skip_client=0 # 变量赋值 skip_client
fi # 结束控制块

export DEBIAN_FRONTEND=noninteractive # 导出环境变量
# GitHub 托管 runner 上的普通用户对 apt 锁无写权限，需要 sudo；qemu 容器内是 root
APT="apt-get" # 变量赋值 APT
if [ "$(id -u)" -ne 0 ]; then # 条件判断
    APT="sudo apt-get" # 变量赋值 APT
fi # 结束控制块
$APT update # 执行命令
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
    libxdo-dev # 执行命令

# relay 内嵌最新的 aurora-core WASM，先重建再编译服务端，避免打包过期的浏览器客户端
rustup target add wasm32-unknown-unknown # 执行命令
cargo build -p aurora-web-core --target wasm32-unknown-unknown --release # 执行 Cargo 构建命令
cp target/wasm32-unknown-unknown/release/aurora_web_core.wasm aurora-server/assets/aurora_core.wasm # 复制文件

# 把所有二进制放进同一次 cargo build：逐个 `-p` 编译会让 Cargo 每次重新解析并统一
# feature，导致 tokio/serde/quinn/aurora-common 等共享依赖在不同包之间被重复编译。
if [ "$skip_client" = "0" ]; then # 条件判断
  cargo build --release \
    -p aurora-server --bin aurora-server \
    -p aurora-client --bin aurora-client # 执行命令
else # 否则分支
  cargo build --release \
    -p aurora-server --bin aurora-server # 执行命令
fi # 结束控制块

# 服务端包：单个 aurora-server（内嵌 Web 控制台/浏览器客户端/P2P rendezvous/probe 子命令）。
mkdir -p "dist/$server_pkg" # 创建目录
cp target/release/aurora-server "dist/$server_pkg/" # 复制文件
chmod +x "dist/$server_pkg"/* # 修改文件权限
cp README.md "dist/$server_pkg/" # 复制文件
cp -R docs "dist/$server_pkg/docs" # 复制文件
tar -czf "dist/$server_pkg.tar.gz" -C dist "$server_pkg" # 执行命令
echo "packaged: dist/$server_pkg.tar.gz" # 输出日志信息

# 客户端包：只有控制端 GUI aurora-client（被控端 / P2P 诊断分别是 host / probe 子命令）
if [ "$skip_client" = "0" ]; then # 条件判断
  mkdir -p "dist/$client_pkg" # 创建目录
  cp target/release/aurora-client "dist/$client_pkg/" # 复制文件
  chmod +x "dist/$client_pkg"/* # 修改文件权限
  cp README.md "dist/$client_pkg/" # 复制文件
  cp -R docs "dist/$client_pkg/docs" # 复制文件
  tar -czf "dist/$client_pkg.tar.gz" -C dist "$client_pkg" # 执行命令
  echo "packaged: dist/$client_pkg.tar.gz" # 输出日志信息
fi # 结束控制块
