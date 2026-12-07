# syntax=docker/dockerfile:1
# aurora-relay 多架构镜像（linux/amd64 + linux/arm64）。
# 构建（本机单架构）：
#   docker build -t aurora-relay -f docker/Dockerfile .
# CI 中使用 buildx + qemu 构建双架构镜像，见 .github/workflows/release.yml。

FROM rust:1.89-bookworm AS builder
WORKDIR /app
COPY . .
# relay 内嵌 aurora-core WASM，镜像构建前先重建，保证 /app 与源码同步
RUN rustup target add wasm32-unknown-unknown
RUN cargo build -p aurora-web-core --target wasm32-unknown-unknown --release \
 && cp target/wasm32-unknown-unknown/release/aurora_web_core.wasm crates/aurora-relay/assets/aurora_core.wasm
RUN cargo build --release -p aurora-relay --bin aurora-relay

FROM debian:bookworm-slim
# CA 证书：relay 对上游不做 TLS，但容器内运维与监控探针通常需要 HTTPS。
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/*
RUN useradd --system --uid 10001 --home-dir /nonexistent aurora
COPY --from=builder /app/target/release/aurora-relay /usr/local/bin/aurora-relay
USER aurora
# 容器内默认监听所有接口；生产建议只发布 8765 端口，不放行 UDP。
ENV AURORA_BIND=0.0.0.0:8765
EXPOSE 8765 8766/udp
HEALTHCHECK --interval=30s --timeout=3s --start-period=5s --retries=3 \
    CMD bash -c 'exec 3<>/dev/tcp/127.0.0.1/8765 && printf "GET /health HTTP/1.0\r\n\r\n" >&3 && grep -qm1 "200" <&3'
ENTRYPOINT ["aurora-relay"]
