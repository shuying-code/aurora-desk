# Aurora Desk

<p align="center">🌐 <b>语言 / Language</b>：<a href="README.md">简体中文</a> · <a href="README.en.md">English</a> · <a href="README.zh-TW.md">繁體中文</a> · <a href="README.ja.md">日本語</a> · <a href="README.ko.md">한국어</a> · <a href="README.ru.md">Русский</a> · <a href="README.es.md">Español</a> · <a href="README.fr.md">Français</a> · <a href="README.de.md">Deutsch</a> · <a href="README.pt-BR.md">Português</a></p>

Aurora Desk는 **Rust**로 작성된 종단간 암호화 원격 데스크톱 프로젝트입니다. 단일 데스크톱 앱에서 **원격 연결**, **제어 허용**, **설정**, **도움말**을 제공하며, `0.1.0`은 Windows 로컬 환경에서 릴레이 페어링, 화면 캡처, JPEG 전송, 표시, 키보드/마우스 주입, 잘못된 비밀번호 거부를 검증했습니다. 서버는 단일 바이너리 `aurora-server`(WebSocket 릴레이 + 관리자 콘솔 + 내장 WASM 브라우저 클라이언트 + 내장 UDP P2P rendezvous/STUN)이며, 화면 데이터는 P2P 우선 후 실패 시 릴레이로 자동 폴백됩니다.

<p>
  <img alt="Release Build" src="https://github.com/shuying-code/aurora-desk/actions/workflows/release.yml/badge.svg">
  <img alt="Rust" src="https://img.shields.io/badge/rust-1.89%2B-orange">
  <img alt="Platform" src="https://img.shields.io/badge/platform-Windows%20%7C%20macOS%20%7C%20Linux%20%7C%20Android%20%7C%20Web%20PWA-2f6fed">
  <img alt="License" src="https://img.shields.io/badge/license-Non--Commercial%20(planned)%20%7C%20Cargo%3A%20MIT-yellow">
  <img alt="Release" src="https://img.shields.io/github/v/release/shuying-code/aurora-desk?display_name=tag">
</p>

> [!WARNING]
> 프로덕션 릴리스가 아니며, 실기 검증은 Windows에서만 완료되었습니다(macOS/Linux 미검증).

> [!NOTE]
> 저장소는 **11개 멤버의 병렬 Cargo Workspace**로 구성되며, 통합 워크플로 `.github/workflows/release.yml`과 전체 Rust 소스 중국어 주석이 적용되어 있습니다. 자세한 내용은 [docs/ARCHITECTURE_V2.md](docs/ARCHITECTURE_V2.md), [aurora-server/README.md](aurora-server/README.md), [aurora-client/README.md](aurora-client/README.md)를 참고하세요.

---

## Aurora Desk를 선택하는 이유

- **진정한 종단간 암호화**: `Noise_XXpsk3_25519_ChaChaPoly_BLAKE2s`와 Argon2id 기반 PSK를 사용하며 `aurora-server`는 암호문만 전달합니다.
- **단일 바이너리 서버 + 브라우저 클라이언트**: WS 릴레이, UDP P2P rendezvous/STUN, `/admin`, `/app`(WASM)을 한 프로세스에 통합. 외부 DB/CDN 불필요.
- **P2P 우선 + 자동 폴백**: UDP 홀 펀칭 후 QUIC + Noise로 화면을 전송하고 실패/5초 무응답 시 릴레이로 자동 전환.
- **11-Crate 병렬 구조**: `aurora-proto`는 `tokio`/`quinn` 비의존으로 WASM 호환. 데스크톱/Android/서버 경계가 명확합니다.
- **저지연 부분 업데이트**: Windows WGC 지속 캡처, 64×64 타일 차분(`FrameRect`), 단일 프레임 백프레셔, 정지 화면 무트래픽, 로컬 브라우저 워크벤치 및 트레이 지원.

---

## 기능

- **4페이지 데스크톱 GUI**: 연결, 공유(호스트), 설정, 도움말(오프라인 문서 내장). Aurora Glass(`Nebula / Mica / Solid`, Win11 DWM Mica).
- **캡처 & 차분 업데이트**: `xcap`(Windows WGC 우선), 64×64 타일 차분(`FrameRect`, 65% 초과 시 전체 프레임), 300 프레임마다 전체 재동기화.
- **다중 클라이언트 좌석**: 최신 host + relay에서 제어 1석 + 관람 3석(각각 독립 Noise 핸드셰이크).
- **IPv4/IPv6 듀얼스택 & 재연결**: 병렬 프로브로 최적 경로 선택, 인증 후 30초 하트비트 및 지수 백오프 재연결.
- **저지연 네이티브 영상 경로**: 동일 버전 네이티브 피어 간 일반 영상만 1바이트 마커 평문 고속 경로 협상(입력/클립보드/파일/잠금화면은 항상 Noise 암호화). `AURORA_SECURE_VIDEO=1`로 강제 암호화 가능.
- **관리 콘솔 `/admin` & 브라우저 `/app`**: 30분 슬라이딩 `HttpOnly + SameSite=Strict` Cookie. `/app`은 WASM Noise 클라이언트(릴레이 전용).
- **로컬 브라우저 워크벤치**: `http://127.0.0.1:17865/`(일회용 토큰 자동 주입), `Ctrl+Alt+Shift+A` 표시/숨김, 창 닫기 시 백그라운드 유지.
- **클립보드·파일 전송**: 텍스트(12 KiB)/PNG(4096×4096, 4 MiB) 양방향. 데스크톱 파일 전송 최대 4 GiB(60 KiB 청크, `FileDigest` SHA-256, 16 GiB 기본 쿼터).
- **녹화·잠금·트레이**: `--record <DIR>` MJPEG 녹화, 오입력 5/10/20회(10분) → 1/5/30분 잠금(`AURORA_HOST_LOCKOUT=off`), 트레이 및 `--hidden` 자동 시작.
- **미구현**: 오디오, 파일 클립보드, 계정/디바이스 디렉터리, 승인 백엔드, TURN, 공용 NAT 검증, 코드 서명/공증/자동 업데이트.

---

## 기술 스택 및 아키텍처

| 계층 | 기술 |
| --- | --- |
| 비동기 / 네트워크 | `tokio 1`, `tokio-tungstenite 0.30`, `quinn 0.11.12` (QUIC + `rustls-ring`) |
| 서버 Web / WS | `axum 0.8` (`ws`), `subtle 2.6`, 동일 출처 정적 자산 / PWA |
| 암호 / 프로토콜 | `snow 0.10.2`, `argon2 0.5`, `sha2 0.10`, `zeroize 1.9`, `bincode 1.3` |
| GUI / 렌더링 | `eframe 0.31.1` / `egui 0.31.1`, `wgpu 24.0` (DX12, `glow` 폴백) |
| 캡처 / 입력 | `xcap 0.9.11`, `mozjpeg 0.10`, `zune-jpeg 0.4.14`, `fast_image_resize 6`, `enigo 0.6.1`, 선택적 FFmpeg H.264 |
| Web / 모바일 / 컨테이너 | `aurora-web-core` (WASM), `aurora-android` (APK), `docker/Dockerfile` & `Dockerfile.release` |

```mermaid
flowchart LR
    C["Controller GUI / Android"] -->|"WebSocket"| R["aurora-server (relay + P2P)"]
    B["Browser /app (WASM)"] -->|"WebSocket Noise"| R
    H["Host (xcap + enigo)"] -->|"WebSocket"| R
    C <-->|"Noise_XXpsk3"| H
    C <==>|"QUIC over UDP + Noise"| H
```

11개 Workspace 멤버: `crates/aurora-proto`, `crates/aurora-p2p`, `aurora-server/web-core`, `aurora-server`, `crates/aurora-client-core`, `crates/aurora-video`, `crates/aurora-viewer`, `crates/aurora-host`, `crates/aurora-ui`, `aurora-client`, `aurora-android`.

### 왜 Crate 단위로 나누는가 —— Cargo Workspace 멀티 Crate 병렬 빌드

**Cargo Workspace 멀티 Crate 병렬 빌드를 쓰는 이유(가장 보편적, 최고 ROI)**

Cargo의 병렬 처리 및 증분 캐시 단위는 `.rs` 파일이 아니라 **Crate**입니다. 단일 Crate에서는 타입 검사, 빌림 검사, proc-macro 확장이 단일 스레드로 동작하며 한 줄만 수정해도 Crate 전체가 무효화됩니다. 넓고 평평한 DAG로 나누면 상위 `.rmeta` 메타데이터가 생성되자마자 LLVM codegen을 기다리지 않고 하위 Crate가 병렬 컴파일됩니다. 여기에 `default-members`, `[target.'cfg(...)'.dependencies]`, 단계별 프로필(`[profile.dev]` `debug = "line-tables-only"` + 의존성 `opt-level = 2`, `[profile.release-fast]`, `[profile.release]` `thin LTO` / `lto = "thin"`)을 결합해 빌드 효율을 극대화합니다.

**`aurora-desk`가 정확히 이 11개 Crate인 이유**

기존 1.25 MB `aurora-client` 모놀리스(`app_controller.rs` 299 KB / 7,017줄)는 5개 무거운 스택과 `bin`/`cdylib` 이중 링크가 섞여 있었고, 구 `aurora-common`은 순수 프로토콜을 `quinn`/`tokio`에 묶어 두었습니다. `default-members = ["aurora-server", "aurora-client"]` 기준 11개 Crate로 다음과 같이 분리했습니다.

```mermaid
flowchart BT
    subgraph L0["L0: tokio / GUI 제로 기반 (1-2s .rmeta)"]
        PROTO["aurora-proto<br/>WASM 호환"]
        CC["aurora-client-core<br/>Settings / UiSnapshot / UiCommand"]
    end

    subgraph L1["L1: 5방향 멀티코어 병렬 계층"]
        P2P["aurora-p2p<br/>quinn / STUN"]
        WEB["aurora-web-core<br/>WASM cdylib"]
        VID["aurora-video<br/>wgpu / mozjpeg"]
        HOST["aurora-host<br/>xcap / enigo / Win32"]
        UI["aurora-ui<br/>383 KB 순수 egui"]
    end

    subgraph L2["L2: 공용 뷰어 lib 및 3개 배포 타깃"]
        SRV["aurora-server<br/>bin · default-members"]
        VWR["aurora-viewer<br/>데스크톱 + Android 공용"]
        CLI["aurora-client<br/>bin + UAC build.rs · cdylib 없음 · default-members"]
        AND["aurora-android<br/>cdylib: aurora_client_lib · Host/Axum/트레이 제외"]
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

| 계층 / Crate | 격리된 무거운 의존성 / 경계 | 직접적 이점 |
| --- | --- | --- |
| `crates/aurora-proto` | `tokio`/`quinn` 제로, WASM 호환 | 1–2s `.rmeta`; 서버·데스크톱·`aurora-web-core` 공용 |
| `crates/aurora-p2p` | `quinn`, rendezvous, STUN/NAT 펀칭, 듀얼 스택 전송 | 프로토콜 수정 시 QUIC 분리, WASM 미포함 |
| `aurora-server/web-core` | 브라우저 WASM `cdylib`, `crates/aurora-proto` 재사용 | 데스크톱/서버와 분리된 경량 WASM 빌드 |
| `aurora-server` | WS 릴레이 + 내장 P2P + `/admin` + `/app` 서버 `bin` | GUI/캡처/코덱 의존성 완전 배제 |
| `crates/aurora-client-core` | 설정, `Settings`, DTO, `UiSnapshot`/`UiCommand` 계약 | `model <-> video/clipboard` 순환 의존성 해소로 `aurora-p2p`/`aurora-video`/`aurora-host`/`aurora-ui` 5방향 병렬 빌드 |
| `crates/aurora-video` | `wgpu 24` / `mozjpeg` / `fast_image_resize` / D3D11 / FFmpeg H.264 | UI/네트워크 수정 시 무거운 그래픽·코덱 생략 |
| `crates/aurora-viewer` | `ControllerSession`, 파일 전송, 클립보드, 커서 | 데스크톱과 Android가 공통 재사용 |
| `crates/aurora-host` | 데스크톱 전용: `xcap`, `enigo`, Win32 보안 데스크톱, `HostSession`, 녹화 | Android/WASM에서 제외 |
| `crates/aurora-ui` | 383 KB 순수 `egui` UI 라이브러리 | 무거운 의존성 없이 빠른 UI 증분 빌드 |
| `aurora-client` | 데스크톱 순수 `bin` (`aurora-client` & `aurora-smoke`), CLI, 트레이, 로컬 Axum 콘솔, Windows UAC `build.rs`, `cdylib` 없음 | `bin`/`cdylib` 이중 링크 오버헤드 제거 |
| `crates/aurora-android` | Android 순수 `cdylib` (`aurora_client_lib`), `aurora-host`/`axum`/트레이 제외 | 데스크톱 전용 스택을 제외한 경량 NDK 빌드 |

**증분 및 크로스 타깃 빌드 이점**

- `crates/aurora-ui`(383 KB 순수 `egui`) 수정 시 `aurora-ui`와 얇은 링크만 수행하며 `wgpu`/`mozjpeg`/`xcap`/`quinn`을 건너뜁니다.
- `crates/aurora-proto` 변경 시 약 1–2s 내 `.rmeta`를 방출하여 LLVM codegen 대기 없이 하위를 병렬화합니다.
- `default-members = ["aurora-server", "aurora-client"]`로 일상 데스크톱 빌드에서 WASM과 Android를 제외하며, `aurora-client`는 `cdylib`를 제거하고 `aurora-android`는 `aurora-host`/`axum`/트레이를 생략합니다.
- `[profile.dev]`(`debug = "line-tables-only"`, 의존성 `opt-level = 2`), `[profile.release-fast]`, `[profile.release]`(`thin LTO` / `lto = "thin"`)로 개발 속도와 릴리스 성능을 모두 확보합니다.

---

## 콘솔, 브라우저 클라이언트 & 로컬 워크벤치

- `/admin` (또는 `/`): 3초 폴링으로 실시간 방/IP/기간/P2P 통계를 확인하고 `/app`으로 바로 연결.
- `/app`: 동일 출처 WASM 클라이언트(Windows Edge/Firefox 검증, Safari 미검증).
- `http://127.0.0.1:17865/`: 루프백 전용 데스크톱 워크벤치.

관리자 인증(`AURORA_ADMIN_USERNAME` / `AURORA_ADMIN_PASSWORD`)은 호스트 페어링 비밀번호와 별도입니다. WASM 재빌드: `scripts/build-web-core.ps1`.

---

## 지원 플랫폼

| 플랫폼 | 캡처 | 입력 주입 | 상태 |
| --- | --- | --- | --- |
| Windows 10/11 (x64 / ARM64 실험) | `xcap` (WGC 우선) | `enigo` | ✅ 실기 루프백 검증 완료 |
| macOS (Universal) | 화면 기록 권한 | 손쉬운 사용 권한 | ⚠️ CI 빌드, 미검증 |
| Linux X11 (x64/arm64/armv7/musl) | 코드 경로 존재 | 코드 경로 존재 | ⚠️ CI 빌드, 미검증 |
| Linux Wayland | portal 필요 | 제한됨 | ❌ 미구현 |
| Android (arm64-v8a / armeabi-v7a) | — (제어용) | 터치 | ⚠️ CI APK (`aurora-android`) |
| Web PWA (`/app`) | — (제어용) | 마우스/키보드 | ✅ Edge / Firefox 검증 |

Windows는 시작 시 UAC 승인으로 `aurora-secure-service.exe`를 `%ProgramFiles%\Aurora Desk`에 설치(`--uninstall` 제거)하여 잠금화면/UAC 보안 데스크톱을 지원합니다. 자세한 내용은 [docs/PLATFORM.md](docs/PLATFORM.md).

---

## 빌드

Rust **1.89+**(`edition = "2021"`)가 필요하며 기본 멤버는 `aurora-server`, `aurora-client`입니다.

```powershell
cargo build --release -p aurora-server --bin aurora-server
cargo build --release -p aurora-client --bin aurora-client --bin aurora-smoke
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\build-web-core.ps1
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\build-android.ps1 -Abi all
```

```bash
bash scripts/ci-build-linux.sh linux-x64
cargo build --release --target x86_64-unknown-linux-musl -p aurora-server --bin aurora-server
bash scripts/ci-cross-build-linux.sh aarch64-unknown-linux-gnu aurora-server-linux-arm64
bash scripts/ci-cross-build-linux.sh armv7-unknown-linux-gnueabihf aurora-server-linux-armv7
```

---

## 사전 빌드 / 크로스 플랫폼 아티팩트

- **Releases**: <https://github.com/shuying-code/aurora-desk/releases>
- **통합 워크플로**: [`.github/workflows/release.yml`](.github/workflows/release.yml) (`Release Build`) — Windows / macOS Universal / Linux(x64, musl, arm64, armv7) / Android APK / Web PWA / GHCR 멀티아키 Docker 이미지 / `SHA256SUMS.txt`.

```bash
docker pull ghcr.io/shuying-code/aurora-desk/aurora-server:latest
docker run --rm -p 8765:8765 -p 8765:8765/udp \
  -e AURORA_ADMIN_PASSWORD='<strong-admin-password>' \
  ghcr.io/shuying-code/aurora-desk/aurora-server:latest
# 소스 빌드: docker build -t aurora-server -f docker/Dockerfile .
```

---

## 사용법

```powershell
$env:AURORA_BIND = '127.0.0.1:18765'; $env:AURORA_P2P_BIND = '127.0.0.1:18766'
$env:AURORA_ADMIN_PASSWORD = '<strong-admin-password>'
cargo run -p aurora-server --offline

aurora-server probe --server 127.0.0.1:18766 --code 123456789 --role host --timeout 10
'<pairing-password>' | cargo run -p aurora-client --offline -- host --relay ws://127.0.0.1:18765 --password-stdin --fps 30
cargo run -p aurora-client --offline
```

Windows 로그는 `%APPDATA%\AuroraDesk\logs\aurora-client.log`에 저장됩니다. 상세 가이드는 [docs/USER_GUIDE.md](docs/USER_GUIDE.md).

---

## 설정

| 환경 변수 | 설명 |
| --- | --- |
| `AURORA_BIND` / `AURORA_MAX_ROOMS` | HTTP/WS 바인드(기본 `0.0.0.0:8765`) / 최대 방 수(기본 `4096`) |
| `AURORA_TRUST_PROXY` / `AURORA_ALLOWED_ORIGINS` | 프록시 헤더 신뢰 / WS Origin 허용 목록 |
| `AURORA_ADMIN_USERNAME` / `AURORA_ADMIN_PASSWORD` / `AURORA_ADMIN_CONFIG` | 관리자 인증 정보 및 파일 경로 |
| `AURORA_P2P_ENABLED` / `AURORA_P2P_BIND` / `AURORA_P2P_MAX_ROOMS` / `AURORA_P2P_ROOM_TTL_SECS` | 내장 UDP P2P 설정(기본 `0.0.0.0:8765`) |
| `AURORA_RENDERER` / `AURORA_VSYNC` | `wgpu`(기본)/`glow` 및 VSync |
| `AURORA_SECURE_VIDEO` / `AURORA_HOST_LOCKOUT` / `AURORA_AUTO_P2P` | 전체 암호화, 잠금, 자동 P2P |
| `AURORA_FFMPEG` / `AURORA_H264_GOP` / `AURORA_H264_MAX_BITRATE` | FFmpeg 경로 / H.264 튜닝 |
| `AURORA_START_PAGE` / `AURORA_MASK_SECRETS` / `RUST_LOG` | 초기 페이지, 마스킹, 로그 레벨 |

---

## 워크스페이스 및 데이터 디렉터리

| 플랫폼 | 경로 |
| --- | --- |
| Windows | 로그 `%APPDATA%\AuroraDesk\logs\aurora-client.log`, 보안 서비스 `%ProgramFiles%\Aurora Desk` |
| macOS | `~/Library/Application Support`, LaunchAgent |
| Linux | `$XDG_CONFIG_HOME` / `$XDG_STATE_HOME`, XDG `.desktop` |
| 파일 전송 | `--receive-dir` / `--share-dir`, `.aurora-part-*` 원자적 교체, 기본 16 GiB / 512 MiB 여유 |

---

## API 개요

| 메서드 | 경로 | 인증 | 설명 |
| --- | --- | --- | --- |
| `GET` | `/`, `/admin`, `/app` | 공개 | 관리자 콘솔 / WASM 클라이언트 |
| `GET` | `/health`, `/api/info`, `/api/status` | 공개 | 상태, 프로토콜 버전(`PROTOCOL_VERSION = 7`), 집계 지표 |
| `GET` / `POST` | `/api/admin/session`, `/api/admin/login`, `/api/admin/logout`, `/api/admin/change-password` | 개별 | 관리자 세션(HttpOnly Cookie) |
| `GET` | `/api/admin/overview` | 관리자 Cookie | 방, 코드, IP, P2P 통계 |
| `GET` | `/ws` | 페어링 + Noise | WebSocket 시그널링 / 암호문 전달 |
| `GET` | `/assets/{name}`, `/assets/icons/{name}`, `/manifest.webmanifest`, `/sw.js`, `/favicon.ico` | 공개 | 정적 자산 / PWA |

로컬 워크벤치(`127.0.0.1`): `GET /`, `/assets/app.css`, `/assets/app.js`, `/api/snapshot`, `/api/frame`, `POST /api/command`. UDP P2P 기본 `8765/udp`.

---

## 프로젝트 구조

```text
aurora-desk/
├─ Cargo.toml                     # 11-member Workspace
├─ README.md                      # + 9개 언어 README
├─ start-server.bat
├─ crates/                        # aurora-proto / p2p / client-core / video / viewer / host / ui / android
├─ aurora-server/                 # 서버 + assets/ + web-core/ + README.md
├─ aurora-client/                 # 데스크톱 + aurora-smoke + README.md
├─ docker/                        # Dockerfile / Dockerfile.release
├─ scripts/                       # 빌드 / 패키징 스크립트
├─ docs/                          # 설계 / 운영 문서
└─ .github/workflows/release.yml  # 통합 Release Build 워크플로
```

---

## 검증

- `2026-12-09`(Windows 11 `10.0.26200`, Rust `1.97.1`): `cargo check`, `cargo test`(206 통과), `cargo fmt --check`, `cargo build --release` 모두 통과.
- Windows 루프백에서 캡처(`1280×720` / `1600×900`), 타일 부분 업데이트, 입력 주입, 재연결, P2P(기존 독립 서버 기록), Edge/Firefox `/admin` & `/app`, 양방향 파일 전송, 로컬 워크벤치 검증 완료.
- 보안 경계: 릴레이는 `payload`를 복호화할 수 없으나 `/app` WASM은 동일 출처 배포이므로 공인 노출 시 `wss://`와 `AURORA_TRUST_PROXY=1`을 반드시 설정하세요. [docs/SECURITY.md](docs/SECURITY.md).

---

## FAQ

- **별도 P2P 서버가 필요한가요?** 아니요. `aurora-server`에 UDP `8765`로 내장되어 있습니다(`AURORA_P2P_ENABLED=0`으로 비활성화).
- **창을 닫아도 종료되지 않는 이유는?** 트레이로 숨겨지며 로컬 워크벤치가 유지됩니다(`Ctrl+Alt+Shift+A` 토글). 완전 종료는 메뉴의 완전 종료를 사용하세요.
- **외부 공개 주의사항은?** Caddy/Nginx TLS(`wss://`) 뒤에 두고 `AURORA_BIND=127.0.0.1:8765`, `AURORA_TRUST_PROXY=1`, 강력한 `AURORA_ADMIN_PASSWORD`를 설정하세요.

---

## 이슈 및 피드백

<https://github.com/shuying-code/aurora-desk/issues/new/choose> (비밀번호, PSK, 세션 코드, 개인키는 절대 첨부하지 마세요). 보안 제보는 [docs/SECURITY.md](docs/SECURITY.md) 참고.

---

## 업데이트 요약

- **11-Crate 병렬 Cargo Workspace** 분리 완료.
- **통합 워크플로** [`.github/workflows/release.yml`](.github/workflows/release.yml) (`Release Build`)로 멀티 플랫폼 패키징, GHCR 이미지, `SHA256SUMS.txt` 자동 생성.
- **전체 Rust 소스 중국어 주석** 적용 및 `aurora-server` 단일 프로세스 통합(`PROTOCOL_VERSION = 7`).

---

## 문서

| 파일 | 설명 |
| --- | --- |
| [docs/USER_GUIDE.md](docs/USER_GUIDE.md) | 사용자 가이드 |
| [docs/PROTOCOL.md](docs/PROTOCOL.md) | 프로토콜 명세 |
| [docs/SECURITY.md](docs/SECURITY.md) | 보안 모델 |
| [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) | 아키텍처 설계 |
| [docs/ARCHITECTURE_V2.md](docs/ARCHITECTURE_V2.md) | V2 저지연 아키텍처 |
| [docs/DEPLOYMENT.md](docs/DEPLOYMENT.md) | 배포 및 TLS |
| [docs/PACKAGING.md](docs/PACKAGING.md) | 패키징 매트릭스 |
| [docs/PLATFORM.md](docs/PLATFORM.md) | 플랫폼 지원 |
| [docs/ROADMAP.md](docs/ROADMAP.md) | 로드맵 |
| [docs/TESTING.md](docs/TESTING.md) | 테스트 및 검증 |
| [aurora-server/README.md](aurora-server/README.md) | 서버 모듈 설명 |
| [aurora-client/README.md](aurora-client/README.md) | 클라이언트 모듈 설명 |

---

## 라이선스

비상업 라이선스 예정(개인 학습·연구·비상업적 사용 허용, 상업적 이용·호스팅·재배포는 서면 허가 필요). 현재 Cargo 메타데이터는 `license = "MIT"`이며 저장소에 `LICENSE` 파일이 없습니다. 정식 배포 전 본문과 일치시켜야 합니다.
