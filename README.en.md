<a id="readme-top"></a>

<div align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/banner-dark.svg" />
    <source media="(prefers-color-scheme: light)" srcset="assets/banner-light.svg" />
    <img alt="Aurora Desk" src="assets/banner-dark.svg" width="100%" />
  </picture>
</div>
# Aurora Desk

<p align="center">🌐 <b>语言 / Language</b>：<a href="README.md">简体中文</a> · <a href="README.en.md">English</a> · <a href="README.zh-TW.md">繁體中文</a> · <a href="README.ja.md">日本語</a> · <a href="README.ko.md">한국어</a> · <a href="README.ru.md">Русский</a> · <a href="README.es.md">Español</a> · <a href="README.fr.md">Français</a> · <a href="README.de.md">Deutsch</a> · <a href="README.pt-BR.md">Português</a></p>

Aurora Desk is an end-to-end encrypted remote desktop application written in **Rust**. Its target design packs **Connect**, **Share (Host)**, **Settings**, and **Help** into a single desktop app. `0.1.0` completes a real loopback end-to-end flow on Windows: relay room pairing, host screen capture, JPEG frame streaming, controller display, keyboard/mouse injection, and wrong-password rejection. The backend is a single binary, `aurora-server` (WebSocket relay + same-origin admin console + embedded WASM browser client + built-in UDP P2P rendezvous/STUN, enabled by default with no extra process). The screen data plane prefers direct P2P and falls back to relay automatically on failure.

<p>
  <a href="https://github.com/shuying-code/aurora-desk/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/shuying-code/aurora-desk/actions/workflows/ci.yml/badge.svg"></a>
  <img alt="Release Build" src="https://github.com/shuying-code/aurora-desk/actions/workflows/release.yml/badge.svg">
  <img alt="Rust" src="https://img.shields.io/badge/rust-1.89%2B-orange">
  <img alt="Platform" src="https://img.shields.io/badge/platform-Windows%20%7C%20macOS%20%7C%20Linux%20%7C%20Android%20%7C%20Web%20PWA-2f6fed">
  <img alt="License" src="https://img.shields.io/badge/license-Non--Commercial%20(planned)%20%7C%20Cargo%3A%20MIT-yellow">
  <img alt="Release" src="https://img.shields.io/github/v/release/shuying-code/aurora-desk?display_name=tag">
</p>

> [!WARNING]
> This is not a production release and is not fully verified across Windows/macOS/Linux. Real-machine validation has only been completed on Windows; macOS and Linux paths remain unverified.

> [!NOTE]
> The repository is organized as an **11-member parallel Cargo workspace** with Chinese line comments across the Rust source and a single unified `.github/workflows/release.yml` workflow. See [docs/ARCHITECTURE_V2.md](docs/ARCHITECTURE_V2.md), [aurora-server/README.md](aurora-server/README.md), and [aurora-client/README.md](aurora-client/README.md).

---

## Why Choose Aurora Desk

- **True end-to-end encryption (zero-trust relay)**: Controller and host run `Noise_XXpsk3_25519_ChaChaPoly_BLAKE2s` with a PSK derived via Argon2id from the pairing password and session code. `aurora-server` only forwards ciphertext and never sees passwords, PSKs, or keys.
- **Single-binary server with built-in web client**: `aurora-server` combines the WebSocket relay, UDP P2P rendezvous/STUN, `/admin` console, and `/app` WASM browser client—no database, external CDN, or multi-process orchestration required.
- **P2P-first with automatic relay fallback**: After UDP hole punching, screen frames flow over QUIC + Noise; failure or 5 seconds of silence falls back to the WebSocket relay automatically.
- **11-crate parallel workspace**: Clean separation between wire protocol (`aurora-proto`, zero `tokio`/`quinn`, WASM-compatible), P2P, video pipeline, viewer, host, UI, desktop binary, Android `cdylib`, server, and WASM core.
- **Low-latency partial updates**: Continuous Windows Graphics Capture (WGC), 64×64 tile dirty-rect encoding (`FrameRect`), single-frame-in-flight backpressure, zero video traffic on static screens, local browser workbench, and system tray support.

---

## Features

- **Single desktop app (4 pages)**: `Connect`, `Share (Host)`, `Settings`, and `Help` (with offline embedded user guide and deployment docs). Aurora Glass styling with selectable `Nebula / Mica / Solid` materials (DWM Mica on Windows 11).
- **Screen capture & dirty-rect pipeline**: `xcap` capture (persistent WGC on Windows 10/11 with fallback). JPEG frames are split into `FrameChunk` / `FrameRect` patches using 64×64 tile diffs (falls back to full frame above 65% dirty area); full resync every 300 partial frames or on path switch/keyframe request. Input injection triggers immediate capture (8 ms throttle).
- **Multi-client rooms**: Updated host + relay support up to 1 controller seat + 3 viewer seats per session code (each with an independent Noise handshake; input, clipboard, file transfer, and P2P belong to the primary controller seat).
- **Adaptive relay & IPv4/IPv6 dual-stack**: Concurrent IPv4/IPv6 probing picks the fastest reachable relay path; automatic reconnect with exponential backoff (30 s heartbeat timeout post-auth).
- **Built-in UDP P2P rendezvous & STUN**: Same UDP port supports endpoint exchange, hole punching (120 s room TTL, per-IP rate limiting), and basic STUN Binding (`XOR-MAPPED-ADDRESS`). Post-punch QUIC + Noise carries screen frames; control messages remain on relay.
- **Low-latency native video channel (opt-out)**: Same-version native peers can negotiate a 1-byte marker plaintext video fast path for normal frames/cursor metadata; input, clipboard, and files always stay Noise-encrypted. Windows Lock Screen/Winlogon frames are always Noise-sealed via relay. Set `AURORA_SECURE_VIDEO=1` on the host to force full-stream encryption.
- **Admin console (`/admin`) & browser client (`/app`)**: Same-origin admin login (30-min sliding `HttpOnly + SameSite=Strict` cookie; `Secure` behind HTTPS proxy) shows live room snapshots, session codes, source IPs, and durations, and can launch `/app` using WASM `Noise_XXpsk3` directly. Browser client is relay-only (no P2P, clipboard, file transfer, or monitor selection).
- **Local browser workbench**: Desktop client exposes `http://127.0.0.1:17865/` (loopback-only with one-time process token) to connect, share, summon/hide (`Ctrl+Alt+Shift+A`), or fully quit. Closing the native window hides to tray/background.
- **Clipboard sync**: Bidirectional UTF-8 text (12 KiB limit) and PNG image (4096×4096 / 4 MiB limit); enabled in GUI, `--clipboard` for headless host. File clipboard is not implemented.
- **File transfer (desktop only)**: Encrypted over Noise, up to 4 GiB per file in 60 KiB chunks, single-pass streaming with post-transfer `FileDigest` SHA-256 verification, atomic temp-file rename, 512 MiB free-space reserve, and 16 GiB default host receive quota.
- **Local recording & brute-force lockout**: `aurora-client host --record <DIR>` saves MJPEG frames + `frames.jsonl` + `recording.json` (H.264 skipped). Host locks rooms on repeated wrong passwords (5/10/20 failures in 10 min → 1/5/30 min lockout; disable via `AURORA_HOST_LOCKOUT=off`).
- **System tray & autostart**: Tray controls for show/hide, start/stop share, regenerate code, and quit; login autostart with `--hidden`.
- **Not yet implemented**: Audio streaming, file clipboard, persistent user accounts/device directory, approval backend, TURN relay fallback, cross-NAT public validation, code signing/notarization/auto-update.

---

## Tech Stack & Architecture

| Layer | Technology |
| --- | --- |
| Async runtime & net | `tokio 1`, `tokio-tungstenite 0.30` (`rustls-tls-webpki-roots`), `quinn 0.11.12` (QUIC + `rustls-ring`) |
| Server Web / WS | `axum 0.8` (`ws`), `subtle 2.6`, same-origin static assets & PWA |
| Crypto & protocol | `snow 0.10.2` (`Noise_XXpsk3_25519_ChaChaPoly_BLAKE2s`), `argon2 0.5`, `sha2 0.10`, `zeroize 1.9`, `bincode 1.3` |
| GUI & rendering | `eframe 0.31.1` / `egui 0.31.1`, `wgpu 24.0` (DX12 + WGSL; `AURORA_RENDERER=glow` fallback) |
| Capture & video | `xcap 0.9.11` (Windows WGC), `mozjpeg 0.10`, `zune-jpeg 0.4.14`, `fast_image_resize 6`, `image 0.25`, optional FFmpeg H.264 |
| Input & desktop | `enigo 0.6.1`, `tray-icon 0.20`, `auto-launch 0.5`, `clap 4.5`, `windows 0.62` / `windows-sys 0.59` |
| Web / Mobile | `aurora-web-core` (`wasm32-unknown-unknown`), `aurora-android` (`cargo-apk`, arm64-v8a / armeabi-v7a) |
| Containers | `docker/Dockerfile`, `docker/Dockerfile.release` (`linux/amd64` + `linux/arm64`) |

```mermaid
flowchart LR
    C["Controller GUI / Android"] -->|"WebSocket + JSON / Binary"| R["aurora-server<br/>ciphertext relay + embedded P2P"]
    B["Browser /app (WASM)"] -->|"WebSocket Noise_XXpsk3"| R
    H["Host (xcap + enigo)"] -->|"WebSocket"| R
    C <-->|"Noise_XXpsk3 E2EE"| H
    C <==>|"QUIC over punched UDP + Noise"| H
    C -.->|"UDP rendezvous / STUN"| R
    H -.->|"UDP rendezvous / STUN"| R
```

11-member workspace: `crates/aurora-proto`, `crates/aurora-p2p`, `aurora-server/web-core`, `aurora-server`, `crates/aurora-client-core`, `crates/aurora-video`, `crates/aurora-viewer`, `crates/aurora-host`, `aurora-ui`, `aurora-client`, `crates/aurora-android`.

### Why Split by Crate — Cargo Workspace Multi-Crate Parallelism

**Why Cargo Workspace multi-crate parallelism (most common, highest ROI)**

Cargo's concurrency and incremental cache unit is the **Crate** (not individual `.rs` files). Inside a single crate, front-end type-checking, borrow-checking, and proc-macro expansion are single-threaded, and one edit invalidates the whole crate. A wide, flat DAG lets downstream crates compile in parallel as soon as upstream `.rmeta` metadata is emitted (without waiting for LLVM codegen). Combined with `default-members`, `[target.'cfg(...)'.dependencies]`, and tiered profiles (`[profile.dev]` with `debug = "line-tables-only"` and `opt-level = 2` deps, `[profile.release-fast]`, and `[profile.release]` with `thin LTO` / `lto = "thin"`), iteration and release builds both stay fast.

**Why `aurora-desk` is split into these exact 11 crates**

Previously, the 1.25 MB `aurora-client` monolith (`app_controller.rs`: 299 KB / 7,017 lines) mixed 5 heavy stacks with `bin`/`cdylib` double-linking, and `aurora-common` tied pure wire types to `quinn`/`tokio`. Splitting into 11 crates (`default-members = ["aurora-server", "aurora-client"]`) isolates heavy dependencies and decouples targets:

```mermaid
flowchart BT
    subgraph L0["L0: Zero tokio / GUI Foundation (1-2s .rmeta)"]
        PROTO["aurora-proto<br/>WASM compatible"]
        CC["aurora-client-core<br/>Settings / UiSnapshot / UiCommand"]
    end

    subgraph L1["L1: 5-Way Multi-Core Parallel Layer"]
        P2P["aurora-p2p<br/>quinn / STUN"]
        WEB["aurora-web-core<br/>WASM cdylib"]
        VID["aurora-video<br/>wgpu / mozjpeg"]
        HOST["aurora-host<br/>xcap / enigo / Win32"]
        UI["aurora-ui<br/>383 KB pure egui"]
    end

    subgraph L2["L2: Shared Viewer Lib & 3 Delivery Targets"]
        SRV["aurora-server<br/>bin · default-members"]
        VWR["aurora-viewer<br/>Desktop + Android shared"]
        CLI["aurora-client<br/>bin + UAC build.rs · no cdylib · default-members"]
        AND["aurora-android<br/>cdylib: aurora_client_lib · skips Host/Axum/Tray"]
    end

    PROTO --> P2P
    PROTO --> WEB
    PROTO --> CC
    PROTO --> SRV
    P2P --> SRV
    P2P --> VWR
    P2P --> HOST
    CC --> VID
    CC --> HOST
    CC --> UI
    CC --> VWR
    VID --> VWR
    VID --> HOST
    VWR --> CLI
    HOST --> CLI
    UI --> CLI
    VWR --> AND
    UI --> AND
```

| Layer / Crate | Isolated heavy deps or decoupling boundary | Direct benefit |
| --- | --- | --- |
| `crates/aurora-proto` | Zero `tokio`/`quinn`, pure wire/Noise/Argon2id, WASM-compatible | 1–2s `.rmeta`; reused by server, desktop, and `aurora-web-core` WASM |
| `crates/aurora-p2p` | Isolates `quinn`, rendezvous, STUN/NAT punch, dual-stack transport | Keeps QUIC out of WASM and out of pure-protocol rebuilds |
| `aurora-server/web-core` | Browser WASM `cdylib`, reuses `crates/aurora-proto` | Minimal browser build, decoupled from desktop/server stacks |
| `aurora-server` | WS relay + embedded P2P + `/admin` + `/app` server `bin` | Never pulls GUI, capture, or codec crates; lean Docker builds |
| `crates/aurora-client-core` | Config, `Settings` repo, DTOs, `UiSnapshot`/`UiCommand` contracts | Breaks `model <-> video/clipboard` cycles so `aurora-p2p`, `aurora-video`, `aurora-host`, and `aurora-ui` build in 5-way parallel |
| `crates/aurora-video` | Isolates `wgpu 24`, `mozjpeg`, `fast_image_resize`, D3D11, FFmpeg H.264 | UI/network edits skip heavy GPU and codec recompilation |
| `crates/aurora-viewer` | `ControllerSession`, file transfer, clipboard, cursor | Shared cleanly by both desktop and Android |
| `crates/aurora-host` | Desktop-only: `xcap`, `enigo`, Win32 secure desktop, `HostSession`, recording | Excluded from Android and WASM targets |
| `crates/aurora-ui` | 383 KB pure `egui` UI library | Fast standalone UI iteration with no heavy media/I/O deps |
| `aurora-client` | Desktop pure `bin` (`aurora-client` & `aurora-smoke`), CLI, tray, local Axum console, Windows UAC `build.rs` (NO `cdylib`) | Eliminates `bin`/`cdylib` double-linking overhead |
| `crates/aurora-android` | Android pure `cdylib` (`aurora_client_lib`), skips `aurora-host`/`axum`/tray | Lean NDK builds with no desktop-only dependencies |

**Incremental & cross-target build wins**

- **Fast UI iteration**: Editing `crates/aurora-ui` (383 KB pure `egui`) only rebuilds `aurora-ui` and the thin final link, skipping `wgpu`, `mozjpeg`, `xcap`, and `quinn`.
- **`.rmeta` pipelining**: Changes in `crates/aurora-proto` emit `.rmeta` in ~1–2s and immediately fan out to `aurora-p2p`, `aurora-server`, `aurora-web-core`, and client crates without blocking on LLVM codegen.
- **Target hygiene**: `default-members = ["aurora-server", "aurora-client"]` skips WASM and Android during routine desktop builds; `aurora-client` drops `cdylib` double-linking while `aurora-android` drops `aurora-host`/`axum`/tray.
- **Tiered profiles**: `[profile.dev]` (`debug = "line-tables-only"`, `opt-level = 2` deps) keeps runtime codecs/UI responsive and rebuilds fast; `[profile.release-fast]` speeds up release checks; `[profile.release]` uses `thin LTO` (`lto = "thin"`) for shipping binaries.

---

## Console, Browser Client & Local Workbench

| Surface | URL / Entry | Description |
| --- | --- | --- |
| Admin console | `http://<relay>/` or `/admin` | Protected live snapshot (3 s polling), full session codes, IPs, durations, P2P stats, and one-click takeover via `/app` |
| Browser controller | `http://<relay>/app` | Same-origin WASM client running Noise/Argon2id/bincode in-browser (relay-only data plane; Edge/Firefox tested on Windows) |
| Local workbench | `http://127.0.0.1:17865/` | Loopback-only desktop companion with automatic one-time token injection |

Admin credentials use `AURORA_ADMIN_USERNAME` (default `admin`) and `AURORA_ADMIN_PASSWORD` (1–128 chars; falls back to persisted config or built-in default password requiring change on first login). Host pairing password is always separate and never stored by the relay. Rebuild WASM offline with `scripts/build-web-core.ps1`.

---

## Supported Platforms

| Platform | Capture | Injection | Status |
| --- | --- | --- | --- |
| Windows 10/11 (x64 / ARM64 exp.) | `xcap` (WGC preferred) | `enigo` | ✅ Only platform validated end-to-end on real hardware |
| macOS (Universal) | Screen Recording prompt | Accessibility prompt | ⚠️ CI build (`continue-on-error`), unverified on hardware |
| Linux X11 (x64 / arm64 / armv7 / musl) | Code path present | Code path present | ⚠️ CI build, unverified on hardware |
| Linux Wayland | Portal required | Restricted | ❌ Portal not implemented |
| Android (arm64-v8a / armeabi-v7a) | — (controller) | Touch control | ⚠️ CI APK build (`aurora-android`), controller only |
| Web PWA (`/app`) | — (controller) | Mouse/keyboard | ✅ Tested on Windows Edge & Firefox; Safari untested |

Windows UAC elevation (optional, once at startup) also installs `aurora-secure-service.exe` as a LocalSystem service under `%ProgramFiles%\Aurora Desk` to support Winlogon/UAC secure desktop capture and input (uninstall with `--uninstall`). Coordinates are normalized `0..1` inside the captured frame and mapped to DPI-scaled logical desktop coordinates. See [docs/PLATFORM.md](docs/PLATFORM.md).

---

## Build

Requires Rust **1.89+** (`edition = "2021"`). Default workspace members are `aurora-server` and `aurora-client`.

```powershell
# Windows (MSVC)
cargo build --release -p aurora-server --bin aurora-server
cargo build --release -p aurora-client --bin aurora-client --bin aurora-smoke

# Rebuild browser WASM core
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\build-web-core.ps1

# Android APK (NDK r26 + cargo-apk 0.10.0)
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\build-android.ps1 -Abi all
```

```bash
# macOS Universal
rustup target add wasm32-unknown-unknown aarch64-apple-darwin x86_64-apple-darwin
cargo build -p aurora-web-core --target wasm32-unknown-unknown --release
cp target/wasm32-unknown-unknown/release/aurora_web_core.wasm aurora-server/assets/aurora_core.wasm
cargo build --release -p aurora-server --bin aurora-server --target aarch64-apple-darwin
cargo build --release -p aurora-server --bin aurora-server --target x86_64-apple-darwin
cargo build --release -p aurora-client --bin aurora-client --target aarch64-apple-darwin
cargo build --release -p aurora-client --bin aurora-client --target x86_64-apple-darwin

# Linux x64 / static musl / ARM cross-compile
bash scripts/ci-build-linux.sh linux-x64
cargo build --release --target x86_64-unknown-linux-musl -p aurora-server --bin aurora-server
bash scripts/ci-cross-build-linux.sh aarch64-unknown-linux-gnu aurora-server-linux-arm64
bash scripts/ci-cross-build-linux.sh armv7-unknown-linux-gnueabihf aurora-server-linux-armv7
```

---

## Prebuilt / Cross-Platform Artifacts

- **Releases**: <https://github.com/shuying-code/aurora-desk/releases>
- **Unified workflow**: [`.github/workflows/release.yml`](.github/workflows/release.yml) (`Release Build`), triggered manually or on `vXX.XX.XX` tags, builds Windows x64 (+ exp. ARM64), macOS Universal (`Aurora Desk.app`), Linux x64/musl/ARM64/ARMv7, Android APKs, Web PWA bundle (`aurora-web-mobile.zip`), multi-arch Docker image + OCI archive, and `SHA256SUMS.txt`.
- **Docker / GHCR**:

```bash
docker pull ghcr.io/shuying-code/aurora-desk/aurora-server:latest
docker run --rm -p 8765:8765 -p 8765:8765/udp \
  -e AURORA_ADMIN_PASSWORD='<strong-admin-password>' \
  ghcr.io/shuying-code/aurora-desk/aurora-server:latest
# Or build from source:
docker build -t aurora-server -f docker/Dockerfile .
```

---

## Usage

```powershell
# 1. Start server (HTTP/WS + embedded UDP P2P rendezvous)
$env:AURORA_BIND = '127.0.0.1:18765'
$env:AURORA_P2P_BIND = '127.0.0.1:18766'
$env:AURORA_ADMIN_PASSWORD = '<strong-admin-password>'
cargo run -p aurora-server --offline

# 2. Probe P2P connectivity
aurora-server probe --server 127.0.0.1:18766 --code 123456789 --role host --timeout 10
aurora-client probe --server 127.0.0.1:18766 --code 123456789 --role controller --timeout 10

# 3. Start headless host (avoid --password on CLI; prefer --password-stdin or --password-file)
'<pairing-password>' | cargo run -p aurora-client --offline -- host --relay ws://127.0.0.1:18765 --password-stdin --fps 30

# 4. Run smoke test
$env:AURORA_CODE = '<code>'; $env:AURORA_PASSWORD = '<pairing-password>'
cargo run -p aurora-client --bin aurora-smoke --offline -- --relay ws://127.0.0.1:18765 --output frame.png --timeout 30

# 5. Launch desktop GUI (or --hidden for background/tray)
cargo run -p aurora-client --offline
```

Windows `aurora-client.exe` links as a GUI subsystem binary (no console window) and writes logs to `%APPDATA%\AuroraDesk\logs\aurora-client.log`. CLI subcommands (`host`, `probe`) reattach to the parent console.

---

## Configuration

| Variable | Component | Description |
| --- | --- | --- |
| `AURORA_BIND` | `aurora-server` | HTTP/WS bind address (default `0.0.0.0:8765`) |
| `AURORA_MAX_ROOMS` | `aurora-server` | Max concurrent rooms (default `4096`) |
| `AURORA_TRUST_PROXY` | `aurora-server` | Trust `X-Forwarded-For` / `X-Forwarded-Proto` (`1`/`true`/`yes`/`on`) |
| `AURORA_ALLOWED_ORIGINS` | `aurora-server` | Comma-separated WebSocket Origin allowlist |
| `AURORA_ADMIN_USERNAME` / `AURORA_ADMIN_PASSWORD` / `AURORA_ADMIN_CONFIG` | `aurora-server` | Admin account, password (1–128 chars), persisted credential path |
| `AURORA_P2P_ENABLED` / `AURORA_P2P_BIND` / `AURORA_P2P_MAX_ROOMS` / `AURORA_P2P_ROOM_TTL_SECS` | `aurora-server` | Embedded UDP rendezvous toggle (default on), bind (`0.0.0.0:8765`), limits, TTL |
| `AURORA_RENDERER` / `AURORA_VSYNC` | `aurora-client` | `wgpu` D3D12 default (`glow` fallback) and VSync |
| `AURORA_SECURE_VIDEO` | `aurora-host` | `1` forces Noise encryption on all video frames |
| `AURORA_HOST_LOCKOUT` | `aurora-host` | `off` disables per-room wrong-password lockout |
| `AURORA_AUTO_P2P` | `host` / `viewer` | Automatic P2P negotiation toggle |
| `AURORA_FFMPEG` / `AURORA_H264_GOP` / `AURORA_H264_MAX_BITRATE` | `aurora-video` | Custom FFmpeg path and H.264 tuning |
| `AURORA_START_PAGE` / `AURORA_MASK_SECRETS` | `aurora-ui` | Initial page (`connect`/`share`/`settings`) and screenshot password masking |
| `AURORA_RELAY` / `AURORA_CODE` / `AURORA_PASSWORD` / `AURORA_P2P` / `AURORA_REQUIRE_P2P` / `AURORA_SMOKE_OUTPUT` / `AURORA_DOWNLOAD_DIR` | `aurora-smoke` | Smoke test parameters |
| `RUST_LOG` | All | Tracing log filter |

---

## Workspace & Data Directories

| Platform | Paths |
| --- | --- |
| Windows | Logs: `%APPDATA%\AuroraDesk\logs\aurora-client.log`; secure desktop service: `%ProgramFiles%\Aurora Desk`; settings under `%APPDATA%` |
| macOS | `~/Library/Application Support` and `HOME`; autostart via LaunchAgent |
| Linux | `$XDG_CONFIG_HOME` / `$XDG_STATE_HOME`; autostart via XDG `.desktop` |
| File transfer | User-selected `--receive-dir` / `--share-dir`; atomic `.aurora-part-*` temp files, 16 GiB default quota, 512 MiB reserve |

---

## API Overview

| Method | Endpoint | Auth | Purpose |
| --- | --- | --- | --- |
| `GET` | `/` , `/admin` | Public page | Admin login & live session console |
| `GET` | `/app` | Public page | Browser WASM controller |
| `GET` | `/health` | Public | Liveness & embedded P2P stats |
| `GET` | `/api/info` | Public | Service name & protocol version (`PROTOCOL_VERSION = 7`) |
| `GET` | `/api/status` | Public | Aggregate stats (no session codes or member details) |
| `GET` | `/api/admin/session` | Public | Admin auth enabled flag & cookie status |
| `POST` | `/api/admin/login` | Public (rate-limited) | Admin login (`HttpOnly + SameSite=Strict` cookie) |
| `POST` | `/api/admin/logout` | Cookie | Log out admin session |
| `POST` | `/api/admin/change-password` | Cookie | Change admin password |
| `GET` | `/api/admin/overview` | Admin cookie | Live rooms, roles, session codes, source IPs, P2P stats |
| `GET` | `/ws` | Pairing + Noise | WebSocket signaling & ciphertext/video forwarding |
| `GET` | `/assets/{name}`, `/assets/icons/{name}`, `/manifest.webmanifest`, `/sw.js`, `/favicon.ico` | Public | Same-origin static assets, WASM & PWA files |

Local desktop workbench (`127.0.0.1` only): `GET /`, `/assets/app.css`, `/assets/app.js`, `/api/snapshot`, `/api/frame`, `POST /api/command`. Embedded UDP P2P listens on UDP `8765` by default (`AURORA_P2P_BIND`).

---

## Project Structure

```text
aurora-desk/
├─ Cargo.toml                     # 11-member workspace (default-members: aurora-server, aurora-client)
├─ README.md                      # + README.en / zh-TW / ja / ko / ru / es / fr / de / pt-BR
├─ start-server.bat
├─ crates/
│  ├─ aurora-proto/               # Wire protocol, bincode, Noise/Argon2 (WASM-compatible)
│  ├─ aurora-p2p/                 # QUIC, rendezvous signaling, NAT hole punching, dual-stack transport
│  ├─ aurora-client-core/         # Config, settings repo, DTOs, UI/session contracts
│  ├─ aurora-video/               # Video codecs, GPU probe, wgpu NV12 renderer
│  ├─ aurora-viewer/              # Shared desktop/Android controller session, files, clipboard, cursor
│  ├─ aurora-host/                # Desktop host capture, secure desktop, input injection, recording
│  ├─ aurora-ui/                  # Pure egui UI library (Aurora Glass)
│  └─ aurora-android/             # Android controller cdylib
├─ aurora-server/                 # Server binary + assets/ + web-core/ (WASM) + README.md
├─ aurora-client/                 # Desktop binary + aurora-smoke + build.rs + README.md
├─ docker/                        # Dockerfile & Dockerfile.release
├─ scripts/                       # Build, WASM, Android, and Linux CI scripts
├─ docs/                          # Architecture, protocol, security, deployment, packaging, testing, guides
└─ .github/workflows/release.yml  # Unified Release Build workflow
```

---

## Verification

- Last workspace check (`2026-12-09`, Windows 11 `10.0.26200`, Rust `1.97.1`): `cargo check --workspace --offline`, `cargo test --workspace --offline` (206 passing across proto/file/net/relay/p2p/clipboard/host/client/video/web-core), `cargo fmt --all -- --check`, and `cargo build --workspace --release --offline` all passed.
- Real Windows loopback verified: screen capture (`1280×720` / `1600×900`), 64×64 `FrameRect` patches, mouse & `ShiftLeft` / `Ctrl+C` injection, relay restart auto-reconnect, P2P QUIC+Noise data plane (historical standalone server run), Edge & Firefox `/admin` and `/app`, admin takeover flow, bidirectional file transfer (800033 / 500035 bytes with post-transfer `FileDigest` SHA-256), and local browser workbench (`--hidden`, hotkey, close-to-background, full quit).
- Packaging re-verified (`2026-12-09`): Windows x64 server/client zips, Android arm64/armeabi-v7a APKs (`apksigner` verified), and `aurora-web-mobile.zip`.
- Security note: Relay cannot decrypt `payload` (Noise_XXpsk3), but serves the `/app` WASM same-origin (compromised relay can alter web client code). Always terminate TLS externally (`wss://`) and set `AURORA_TRUST_PROXY=1` only behind trusted proxies. Rate limits default to 10 joins/60 s per room, 60 joins/60 s per IP, 8 active rooms & 20 creates/10 min per IP, 4096 max rooms, outbound queue 128. See [docs/SECURITY.md](docs/SECURITY.md).

---

## FAQ

- **Do I need a separate P2P server?** No—`aurora-server` embeds UDP P2P rendezvous and basic STUN Binding on UDP `8765` by default (`AURORA_P2P_ENABLED=0` disables it).
- **Why does closing the window keep the app running?** Closing hides to tray and keeps the local browser workbench alive (`Ctrl+Alt+Shift+A` toggles visibility). Use **Quit completely** in the app or browser workbench to exit.
- **Public deployment checklist?** Put `aurora-server` behind Caddy/Nginx with TLS (`wss://`), set `AURORA_BIND=127.0.0.1:8765`, `AURORA_TRUST_PROXY=1`, forward `X-Forwarded-Proto`, and set a strong `AURORA_ADMIN_PASSWORD`.
- **Why no P2P or file transfer in `/app`?** The browser WASM client currently supports relay-only control; use the desktop client for P2P, clipboard, file transfer, and monitor switching.

---

## Issues & Feedback

Report bugs or suggestions at <https://github.com/shuying-code/aurora-desk/issues/new/choose>. Include version, OS, reproduction steps, and redacted logs (**never post passwords, PSKs, session codes, or keys**). Review [docs/SECURITY.md](docs/SECURITY.md) for security reports.

---

## Changelog Summary

- **11-crate parallel Cargo workspace**: Split into `aurora-proto`, `aurora-p2p`, `aurora-server/web-core`, `aurora-server`, `aurora-client-core`, `aurora-video`, `aurora-viewer`, `aurora-host`, `aurora-ui`, `aurora-client`, and `aurora-android`.
- **Unified release workflow**: Consolidated into [`.github/workflows/release.yml`](.github/workflows/release.yml) (`Release Build`) with auto-incrementing `vXX.XX.XX` tags, multi-platform builds, GHCR dual-arch image, and `SHA256SUMS.txt`.
- **Full Chinese source comments**: Line-level Chinese comments added across workspace Rust sources.
- **Single-process server & protocol v7**: Unified relay, P2P rendezvous/STUN, `/admin`, and `/app` in `aurora-server`; `PROTOCOL_VERSION = 7`.

---

## Documentation

| File | Description |
| --- | --- |
| [docs/USER_GUIDE.md](docs/USER_GUIDE.md) | User guide |
| [docs/PROTOCOL.md](docs/PROTOCOL.md) | Wire protocol contract |
| [docs/SECURITY.md](docs/SECURITY.md) | Security model & threat boundaries |
| [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) | Architecture overview |
| [docs/ARCHITECTURE_V2.md](docs/ARCHITECTURE_V2.md) | V2 low-latency architecture & refactor plan |
| [docs/DEPLOYMENT.md](docs/DEPLOYMENT.md) | Deployment & TLS reverse proxy |
| [docs/PACKAGING.md](docs/PACKAGING.md) | Packaging & artifact matrix |
| [docs/PLATFORM.md](docs/PLATFORM.md) | Platform support & secure desktop service |
| [docs/ROADMAP.md](docs/ROADMAP.md) | Roadmap |
| [docs/TESTING.md](docs/TESTING.md) | Testing & verification records |
| [aurora-server/README.md](aurora-server/README.md) | Server module notes |
| [aurora-client/README.md](aurora-client/README.md) | Client module notes |

---

## License

Planned non-commercial license: free for personal learning, research, and non-commercial use; commercial use, hosted services, or redistribution require separate written permission. Cargo metadata currently still lists `license = "MIT"`, and the repository has no `LICENSE` file; official releases must supply the license text matching this notice.

---

<div align="center">
  <p>
    <a href="#readme-top">⬆️ Back to Top</a> ·
    <a href="https://github.com/shuying-code/aurora-desk/releases">Releases</a> ·
    <a href="https://github.com/shuying-code/aurora-desk/issues">Issues</a> ·
    <a href="https://github.com/shuying-code">More by @shuying-code</a>
  </p>
</div>
