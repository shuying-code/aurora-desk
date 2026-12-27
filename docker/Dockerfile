# syntax=docker/dockerfile:1
# aurora-server 多架构镜像（linux/amd64 + linux/arm64）。
# 构建（本机单架构）：
#   docker build -t aurora-server -f docker/Dockerfile .
# CI 中使用 buildx + qemu 拼装双架构镜像，见 .github/workflows/release.yml。

FROM rust:1.89-bookworm AS builder
WORKDIR /app
COPY . .
# 服务端内嵌 aurora-core WASM，镜像构建前先重建，保证与源码同步
RUN rustup target add wasm32-unknown-unknown
RUN cargo build -p aurora-web-core --target wasm32-unknown-unknown --release \
 && cp target/wasm32-unknown-unknown/release/aurora_web_core.wasm aurora-server/assets/aurora_core.wasm
RUN cargo build --release -p aurora-server --bin aurora-server

FROM debian:bookworm-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/*
RUN useradd --system --uid 10001 --home-dir /nonexistent aurora
COPY --from=builder /app/target/release/aurora-server /usr/local/bin/aurora-server
USER aurora
ENV AURORA_BIND=0.0.0.0:8765
EXPOSE 8765 8765/udp
HEALTHCHECK --interval=30s --timeout=3s --start-period=5s --retries=3 \
    CMD bash -c 'exec 3<>/dev/tcp/127.0.0.1/8765 && printf "GET /health HTTP/1.0\r\n\r\n" >&3 && grep -qm1 "200" <&3'
ENTRYPOINT ["aurora-server"]
