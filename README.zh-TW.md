# Aurora Desk

<p align="center">🌐 <b>語言 / Language</b>：<a href="README.md">简体中文</a> · <a href="README.en.md">English</a> · <a href="README.zh-TW.md">繁體中文</a> · <a href="README.ja.md">日本語</a> · <a href="README.ko.md">한국어</a> · <a href="README.ru.md">Русский</a> · <a href="README.es.md">Español</a> · <a href="README.fr.md">Français</a> · <a href="README.de.md">Deutsch</a> · <a href="README.pt-BR.md">Português</a></p>

Aurora Desk 是一個以 **Rust** 編寫的端對端加密遠端桌面專案，目標形態為單一桌面應用整合「連線遠端」「允許被控」「設定」「說明」四個入口。`0.1.0` 已在 Windows 本機跑通真實核心閉環：中繼配對、被控端螢幕擷取、JPEG 畫面傳輸、主控端顯示、鍵鼠回注與錯誤密碼拒絕。服務端為單一二進位 `aurora-server`（WebSocket 中繼 + 同源管理控制台 + 內嵌 WASM 瀏覽器端 + 內建 UDP P2P rendezvous/STUN，預設啟用）；畫面資料面支援 P2P 直連優先，失敗自動回退中繼。

<p>
  <img alt="Release Build" src="https://github.com/shuying-code/aurora-desk/actions/workflows/release.yml/badge.svg">
  <img alt="Rust" src="https://img.shields.io/badge/rust-1.89%2B-orange">
  <img alt="Platform" src="https://img.shields.io/badge/platform-Windows%20%7C%20macOS%20%7C%20Linux%20%7C%20Android%20%7C%20Web%20PWA-2f6fed">
  <img alt="License" src="https://img.shields.io/badge/license-Non--Commercial%20(planned)%20%7C%20Cargo%3A%20MIT-yellow">
  <img alt="Release" src="https://img.shields.io/github/v/release/shuying-code/aurora-desk?display_name=tag">
</p>

> [!WARNING]
> 本專案目前非正式生產版，也尚未在 macOS/Linux 完成實機驗收；真實實機驗證目前僅在 Windows 完成。

> [!NOTE]
> 倉庫已重組為 **11-member 並行 Cargo Workspace**，並完成全部 Rust 原始碼中文註解與統一發布工作流 `.github/workflows/release.yml`。詳見 [docs/ARCHITECTURE_V2.md](docs/ARCHITECTURE_V2.md)、[aurora-server/README.md](aurora-server/README.md)、[aurora-client/README.md](aurora-client/README.md)。

---

## 為什麼選擇 Aurora Desk

- **端對端加密（零信任中繼）**：採用 `Noise_XXpsk3_25519_ChaChaPoly_BLAKE2s`，PSK 由獨立密碼與會話碼經 Argon2id 派生，`aurora-server` 僅轉發密文。
- **單進程服務端 + 瀏覽器直連**：`aurora-server` 整合 WS 中繼、UDP P2P rendezvous/STUN、`/admin` 控制台與 `/app` WASM 瀏覽器端，無需外部資料庫或 CDN。
- **P2P 優先 + 自動回退**：UDP 打洞後經 QUIC + Noise 傳輸畫面，失敗或 5 秒無資料自動回退中繼。
- **11-Crate 並行架構**：`aurora-proto` 零 `tokio`/`quinn` 相依、天然相容 WASM，桌面、Android 與服務端邊界清晰。
- **低延遲局部更新**：Windows WGC 持續抓屏、64×64 瓦片髒矩形局部更新、單幀在途背壓、靜止畫面零影片流量，內建本機瀏覽器工作台與系統匣。

---

## 功能

- **單應用四頁**：`連線遠端`、`允許被控`、`設定`、`說明`（離線內嵌手冊）；支援「星霧 / 雲母 / 純色」材質（Windows 11 DWM Mica）。
- **擷取與局部更新**：`xcap` 擷取（Windows WGC 持續會話），JPEG 經 `FrameChunk` / `FrameRect` 分片傳輸，64×64 瓦片差異更新（>65% 退回整幀），每 300 個局部幀整幀重同步。
- **多用戶端席位**：新版 host + relay 同一會話最多支援 1 個控制席位 + 3 個觀看席位（獨立 Noise 握手）。
- **IPv4/IPv6 雙棧與重連**：並發探測選擇較快線路；認證後 30 秒心跳逾時與指數退避重連。
- **低延遲明文畫面通道（可關閉）**：同版本原生用戶端協商後，一般畫面走 1 位元組標記明文通道；鍵鼠/剪貼簿/檔案與 Windows 鎖定畫面始終 Noise 加密。`AURORA_SECURE_VIDEO=1` 可強制全鏈路加密。
- **管理台 `/admin` 與瀏覽器端 `/app`**：`/admin` 使用 30 分鐘滑動 `HttpOnly + SameSite=Strict` Cookie；`/app` 在 WASM 內完成 Noise 握手（僅 relay 資料面，不支援 P2P/剪貼簿/檔案/螢幕切換）。
- **本機瀏覽器工作台**：預設監聽 `http://127.0.0.1:17865/`（一次性令牌）；`Ctrl+Alt+Shift+A` 顯示/隱藏視窗；關閉視窗僅隱藏至背景，「徹底退出」為唯一正常結束入口。
- **剪貼簿與檔案傳輸**：雙向文字（12 KiB）與 PNG 圖片（4096×4096 / 4 MiB）；桌面端檔案傳輸支援 4 GiB、60 KiB 分片、單遍串流 `FileDigest` SHA-256 校驗、暫存檔原子更名與 16 GiB 預設配額。
- **本地錄影、鎖定與系統匣**：`aurora-client host --record <DIR>` 錄製 MJPEG；錯誤密碼 10 分鐘內 5/10/20 次鎖定 1/5/30 分鐘（`AURORA_HOST_LOCKOUT=off` 可關）；系統匣與 `--hidden` 開機自啟。
- **尚未實作**：音訊傳輸、檔案剪貼簿、多帳號/設備目錄、審批後台、TURN 中繼、公網 NAT 驗收與簽章/公證/自動更新。

---

## 技術棧與架構

| 層級 | 技術 |
| --- | --- |
| 非同步 / 網路 | `tokio 1`、`tokio-tungstenite 0.30`、`quinn 0.11.12`（QUIC + `rustls-ring`） |
| 服務端 Web / WS | `axum 0.8`（`ws`）、`subtle 2.6`、同源靜態資源與 PWA |
| 密碼學 / 協定 | `snow 0.10.2`、`argon2 0.5`、`sha2 0.10`、`zeroize 1.9`、`bincode 1.3` |
| 介面 / 渲染 | `eframe 0.31.1` / `egui 0.31.1`、`wgpu 24.0`（DX12，`AURORA_RENDERER=glow` 回退） |
| 影音擷取 / 輸入 | `xcap 0.9.11`、`mozjpeg 0.10`、`zune-jpeg 0.4.14`、`fast_image_resize 6`、`enigo 0.6.1`、可選 FFmpeg H.264 |
| Web / 行動端 / 容器 | `aurora-web-core`（WASM）、`aurora-android`（APK）、`docker/Dockerfile` & `Dockerfile.release` |

```mermaid
flowchart LR
    C["Controller GUI / Android"] -->|"WebSocket"| R["aurora-server (relay + P2P)"]
    B["Browser /app (WASM)"] -->|"WebSocket Noise"| R
    H["Host (xcap + enigo)"] -->|"WebSocket"| R
    C <-->|"Noise_XXpsk3"| H
    C <==>|"QUIC over UDP + Noise"| H
```

11 個 Workspace 成員：`crates/aurora-proto`、`crates/aurora-p2p`、`aurora-server/web-core`、`aurora-server`、`crates/aurora-client-core`、`crates/aurora-video`、`crates/aurora-viewer`、`crates/aurora-host`、`crates/aurora-ui`、`aurora-client`、`aurora-android`。

### 為什麼按 Crate（套件）劃分 —— Cargo Workspace 多 Crate 平行編譯

**為何採用 Cargo Workspace 多 Crate 平行編譯（最常見、ROI 最高）**

Cargo 的並行排程與增量快取最小單位是 **Crate**（而非單一 `.rs` 檔案）。單一 Crate 的前端型別檢查、借用檢查與巨集展開皆為單執行緒，只要改一行就會讓整個 Crate 失效重編。拆成寬而扁平的 DAG 後，上游 Crate 只要輸出 `.rmeta` 中繼資料，下游 Crate 即可立即平行編譯，無須等待 LLVM codegen。再搭配 `default-members`、`[target.'cfg(...)'.dependencies]` 與分層 Profile（`[profile.dev]` 使用 `debug = "line-tables-only"` 與依賴 `opt-level = 2`、`[profile.release-fast]`、`[profile.release]` 使用 `thin LTO` / `lto = "thin"`），即可大幅縮短日常增量與發布建置時間。

**為何 `aurora-desk` 恰好拆為這 11 個 Crate**

過去 1.25 MB 的 `aurora-client` 單體（`app_controller.rs` 299 KB / 7,017 行）混入 5 套重型技術棧並同時產生 `bin`/`cdylib` 雙重連結，而舊 `aurora-common` 又將純協定與 `quinn`/`tokio` 綁死。重切為 11 個 Crate（`default-members = ["aurora-server", "aurora-client"]`）後：

```mermaid
flowchart BT
    subgraph L0["L0: 零 tokio / GUI 底座（1-2s .rmeta）"]
        PROTO["aurora-proto<br/>WASM 相容"]
        CC["aurora-client-core<br/>Settings / UiSnapshot / UiCommand"]
    end

    subgraph L1["L1: 5 路多核平行層"]
        P2P["aurora-p2p<br/>quinn / STUN"]
        WEB["aurora-web-core<br/>WASM cdylib"]
        VID["aurora-video<br/>wgpu / mozjpeg"]
        HOST["aurora-host<br/>xcap / enigo / Win32"]
        UI["aurora-ui<br/>383 KB 純 egui"]
    end

    subgraph L2["L2: 共用控制端函式庫與 3 個交付目標"]
        SRV["aurora-server<br/>bin · default-members"]
        VWR["aurora-viewer<br/>桌面 + Android 共用"]
        CLI["aurora-client<br/>bin + UAC build.rs · 無 cdylib · default-members"]
        AND["aurora-android<br/>cdylib: aurora_client_lib · 略過 Host/Axum/系統匣"]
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

| 層級 / Crate | 隔離的重型依賴或解耦邊界 | 直接效益 |
| --- | --- | --- |
| `crates/aurora-proto` | 零 `tokio`/`quinn`，WASM 相容 | 1–2s 產出 `.rmeta`，由服務端、桌面端與 `aurora-web-core` 共用 |
| `crates/aurora-p2p` | 隔離 `quinn`、rendezvous、STUN/NAT 打洞與雙棧傳輸 | 協定修改不牽動 QUIC，WASM 零引入 |
| `aurora-server/web-core` | 瀏覽器 WASM `cdylib`，僅重用 `crates/aurora-proto` | 獨立輕量 WASM 建置 |
| `aurora-server` | WS 中繼 + 內嵌 P2P + `/admin` + `/app` 服務端 `bin` | 與桌面 GUI / 擷取依賴完全隔離 |
| `crates/aurora-client-core` | 設定、`Settings` 倉庫、DTO、`UiSnapshot`/`UiCommand` 契約 | 打破 `model <-> video/clipboard` 循環依賴，讓 `aurora-p2p`/`aurora-video`/`aurora-host`/`aurora-ui` 可 5 路平行編譯 |
| `crates/aurora-video` | `wgpu 24` / `mozjpeg` / `fast_image_resize` / D3D11 / FFmpeg H.264 | 改介面或網路時跳過重型影像與著色器編譯 |
| `crates/aurora-viewer` | `ControllerSession`、檔案傳輸、剪貼簿、游標 | 桌面端與 Android 共用同一套控制端邏輯 |
| `crates/aurora-host` | 僅桌面端：`xcap`、`enigo`、Win32 安全桌面、`HostSession`、錄影 | Android 與 WASM 完全排除 |
| `crates/aurora-ui` | 383 KB 純 `egui` 介面庫 | 無重型 I/O 或媒體依賴，改 UI 秒級重編 |
| `aurora-client` | 桌面純 `bin`（`aurora-client` 與 `aurora-smoke`）、CLI、系統匣、本機 Axum 控制台、Windows UAC `build.rs`，無 `cdylib` | 消除 `bin`/`cdylib` 雙重連結開銷 |
| `crates/aurora-android` | Android 純 `cdylib`（`aurora_client_lib`），略過 `aurora-host`/`axum`/系統匣 | 精簡 NDK 建置，不拉入桌面專屬套件 |

**增量與跨目標建置效益**

- 修改 `crates/aurora-ui`（383 KB 純 `egui`）僅重編 `aurora-ui` 與薄連結，跳過 `wgpu`/`mozjpeg`/`xcap`/`quinn`。
- 修改 `crates/aurora-proto` 約 1–2s 產出 `.rmeta`，立即並行推動下游各 Crate，不被 LLVM codegen 卡住。
- `default-members = ["aurora-server", "aurora-client"]` 在日常桌面建置中跳過 WASM 與 Android；`aurora-client` 去除 `cdylib`，`aurora-android` 排除桌面專屬依賴。
- 分層 Profile：`[profile.dev]`（`debug = "line-tables-only"` + 依賴 `opt-level = 2`）、`[profile.release-fast]` 與 `[profile.release]`（`thin LTO` / `lto = "thin"`）兼顧開發體驗與發布效能。

---

## 控制台、瀏覽器用戶端與本機工作台

| 介面 | 路徑 | 說明 |
| --- | --- | --- |
| 管理控制台 | `http://<relay>/` 或 `/admin` | 3 秒輪詢受保護快照，顯示完整會話碼/來源 IP/時長與 P2P 統計，可直達 `/app` |
| 瀏覽器控制端 | `http://<relay>/app` | 同源 WASM 加密端（Windows Edge / Firefox 已實測；Safari 未驗收） |
| 本機工作台 | `http://127.0.0.1:17865/` | 僅限回環，自動注入一次性令牌 |

管理員帳號由 `AURORA_ADMIN_USERNAME`（預設 `admin`）與 `AURORA_ADMIN_PASSWORD` 設定，與被控端配對密碼彼此獨立。WASM 可離線重建：`scripts/build-web-core.ps1`。

---

## 支援的平台

| 平台 | 擷取 | 注入 | 狀態 |
| --- | --- | --- | --- |
| Windows 10/11（x64 / ARM64 實驗） | `xcap`（優先 WGC） | `enigo` | ✅ 唯一完成真實硬體閉環驗證 |
| macOS（Universal） | 螢幕錄製授權 | 輔助使用授權 | ⚠️ CI 建置，未實機驗證 |
| Linux X11（x64/arm64/armv7/musl） | 程式碼路徑存在 | 程式碼路徑存在 | ⚠️ CI 建置，未實機驗證 |
| Linux Wayland | 需 portal | 受限 | ❌ 未實作 |
| Android（arm64-v8a / armeabi-v7a） | —（控制端） | 觸控操作 | ⚠️ CI APK（`aurora-android`） |
| Web PWA（`/app`） | —（控制端） | 鍵鼠回傳 | ✅ Edge / Firefox 實測 |

Windows 啟動時可集中請求一次 UAC 授權以安裝 `aurora-secure-service.exe` 至 `%ProgramFiles%\Aurora Desk`（`--uninstall` 卸載），支援鎖定畫面與 UAC 安全桌面。座標為歸一化 `0..1` 映射至 DPI 邏輯桌面。詳見 [docs/PLATFORM.md](docs/PLATFORM.md)。

---

## 建置

需要 Rust **1.89+**（`edition = "2021"`），預設 `default-members` 為 `aurora-server` 與 `aurora-client`。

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

## 預編譯 / 跨平台產物

- **Releases**：<https://github.com/shuying-code/aurora-desk/releases>
- **統一發布工作流**：[`.github/workflows/release.yml`](.github/workflows/release.yml)（`Release Build`），支援手動或 `vXX.XX.XX` 標籤觸發，產出 Windows / macOS Universal / Linux（x64、musl、arm64、armv7）/ Android APK / Web PWA / Docker 雙架構映像與 `SHA256SUMS.txt`。

```bash
docker pull ghcr.io/shuying-code/aurora-desk/aurora-server:latest
docker run --rm -p 8765:8765 -p 8765:8765/udp \
  -e AURORA_ADMIN_PASSWORD='<強管理員密碼>' \
  ghcr.io/shuying-code/aurora-desk/aurora-server:latest
# 或由原始碼建置：docker build -t aurora-server -f docker/Dockerfile .
```

---

## 使用

```powershell
$env:AURORA_BIND = '127.0.0.1:18765'; $env:AURORA_P2P_BIND = '127.0.0.1:18766'
$env:AURORA_ADMIN_PASSWORD = '<強管理員密碼>'
cargo run -p aurora-server --offline

aurora-server probe --server 127.0.0.1:18766 --code 123456789 --role host --timeout 10
'<配對密碼>' | cargo run -p aurora-client --offline -- host --relay ws://127.0.0.1:18765 --password-stdin --fps 30
cargo run -p aurora-client --offline
```

Windows 下 `aurora-client.exe` 為 GUI 子系統無黑框，日誌寫入 `%APPDATA%\AuroraDesk\logs\aurora-client.log`。詳細步驟見 [docs/USER_GUIDE.md](docs/USER_GUIDE.md)。

---

## 設定

| 變數 | 說明 |
| --- | --- |
| `AURORA_BIND` / `AURORA_MAX_ROOMS` | HTTP/WS 監聽位址（預設 `0.0.0.0:8765`）與房間上限（預設 `4096`） |
| `AURORA_TRUST_PROXY` / `AURORA_ALLOWED_ORIGINS` | 信任反向代理標頭與 WS Origin 白名單 |
| `AURORA_ADMIN_USERNAME` / `AURORA_ADMIN_PASSWORD` / `AURORA_ADMIN_CONFIG` | 管理員帳號、密碼與持久化設定檔 |
| `AURORA_P2P_ENABLED` / `AURORA_P2P_BIND` / `AURORA_P2P_MAX_ROOMS` / `AURORA_P2P_ROOM_TTL_SECS` | 內建 UDP P2P 開關、位址（預設 `0.0.0.0:8765`）、上限與 TTL |
| `AURORA_RENDERER` / `AURORA_VSYNC` | `wgpu`（預設）或 `glow` 回退與垂直同步 |
| `AURORA_SECURE_VIDEO` / `AURORA_HOST_LOCKOUT` / `AURORA_AUTO_P2P` | 強制加密視訊、密碼失敗鎖定開關與自動 P2P |
| `AURORA_FFMPEG` / `AURORA_H264_GOP` / `AURORA_H264_MAX_BITRATE` | 自訂 FFmpeg 與 H.264 參數 |
| `AURORA_START_PAGE` / `AURORA_MASK_SECRETS` / `RUST_LOG` | 初始頁、遮罩密碼與日誌級別 |

---

## 工作區與資料目錄

| 平台 | 路徑說明 |
| --- | --- |
| Windows | `%APPDATA%\AuroraDesk\logs\aurora-client.log`；安全桌面服務 `%ProgramFiles%\Aurora Desk` |
| macOS | `~/Library/Application Support`；開機自啟 LaunchAgent |
| Linux | `$XDG_CONFIG_HOME` / `$XDG_STATE_HOME`；開機自啟 XDG `.desktop` |
| 檔案傳輸 | 由 `--receive-dir` / `--share-dir` 指定，暫存檔 `.aurora-part-*`，預設配額 16 GiB、保留 512 MiB |

---

## API 概覽

| 方法 | 路徑 | 認證 | 說明 |
| --- | --- | --- | --- |
| `GET` | `/`、`/admin`、`/app` | 公開頁面 | 管理控制台與 WASM 瀏覽器端 |
| `GET` | `/health`、`/api/info`、`/api/status` | 公開 | 存活狀態、協定版本（`PROTOCOL_VERSION = 7`）與聚合統計 |
| `GET` / `POST` | `/api/admin/session`、`/api/admin/login`、`/api/admin/logout`、`/api/admin/change-password` | 視端點 | 管理員會話管理（HttpOnly Cookie） |
| `GET` | `/api/admin/overview` | 管理員 Cookie | 線上房間、會話碼、來源 IP 與 P2P 統計 |
| `GET` | `/ws` | 配對 + Noise | 信令與密文/畫面轉發 |
| `GET` | `/assets/{name}`、`/assets/icons/{name}`、`/manifest.webmanifest`、`/sw.js`、`/favicon.ico` | 公開 | 同源靜態資源與 PWA |

本機工作台（`127.0.0.1`）：`GET /`、`/assets/app.css`、`/assets/app.js`、`/api/snapshot`、`/api/frame`、`POST /api/command`。UDP P2P 預設同埠 `8765`。

---

## 專案結構

```text
aurora-desk/
├─ Cargo.toml                     # 11-member Workspace（default-members: aurora-server, aurora-client）
├─ README.md                      # 另有 README.en / zh-TW / ja / ko / ru / es / fr / de / pt-BR
├─ start-server.bat
├─ crates/
│  ├─ aurora-proto/               # 純線協定、Noise/Argon2（WASM 相容）
│  ├─ aurora-p2p/                 # QUIC、Rendezvous、NAT 打洞、雙棧傳輸
│  ├─ aurora-client-core/         # 設定、Settings 倉儲與 DTO 契約
│  ├─ aurora-video/               # 編解碼、GPU 探測、wgpu NV12 渲染
│  ├─ aurora-viewer/              # 控制端核心（桌面與 Android 共用）
│  ├─ aurora-host/                # 被控端核心（桌面專用）
│  ├─ aurora-ui/                  # egui 純介面庫
│  └─ aurora-android/             # Android cdylib 入口
├─ aurora-server/                 # 服務端 + assets/ + web-core/ + README.md
├─ aurora-client/                 # 桌面端 + aurora-smoke + README.md
├─ docker/                        # Dockerfile 與 Dockerfile.release
├─ scripts/                       # 建置與打包腳本
├─ docs/                          # 完整設計與操作文件
└─ .github/workflows/release.yml  # 統一發布工作流（Release Build）
```

---

## 驗收

- `2026-12-09`（Windows 11 `10.0.26200`、Rust `1.97.1`）：`cargo check --workspace --offline`、`cargo test --workspace --offline`（206 通過）、`cargo fmt --all -- --check`、`cargo build --workspace --release --offline` 全數通過。
- Windows 本機回環已驗證：畫面擷取（`1280×720` / `1600×900`）、64×64 局部補丁、鍵鼠注入、中繼重啟自動重連、P2P QUIC+Noise 數據面（歷史獨立服務端記錄）、Edge / Firefox `/admin` 與 `/app`、管理員接管、雙向檔案傳輸（`FileDigest` SHA-256）、本機瀏覽器工作台與三端打包校驗。
- 安全提醒：中繼無法解密 `payload`，但 `/app` WASM 由中繼同源下發；公網務必使用 `wss://` 反向代理與 `X-Forwarded-Proto`。詳見 [docs/SECURITY.md](docs/SECURITY.md)。

---

## 常見問題（FAQ）

- **需要另外架設 P2P 伺服器嗎？** 不需要，`aurora-server` 已內建 UDP P2P rendezvous 與基礎 STUN Binding（預設 UDP `8765`，`AURORA_P2P_ENABLED=0` 可關）。
- **關閉視窗為何還在執行？** 預設隱藏至系統匣並保留本機工作台，可用 `Ctrl+Alt+Shift+A` 叫回；完整結束請點「徹底退出」。
- **公網部署注意什麼？** 置於 Caddy/Nginx TLS（`wss://`）後，設 `AURORA_BIND=127.0.0.1:8765`、`AURORA_TRUST_PROXY=1` 與強 `AURORA_ADMIN_PASSWORD`。

---

## 問題回報（Issues）

<https://github.com/shuying-code/aurora-desk/issues/new/choose>（請附上版本、作業系統、重現步驟與去敏日誌，**切勿上傳密碼、PSK 或會話碼截圖**）。安全問題請先閱讀 [docs/SECURITY.md](docs/SECURITY.md)。

---

## 更新摘要

- **11-Crate 並行 Cargo Workspace** 拆分完成，WASM / 桌面 / Android / 服務端邊界清晰。
- **統一發布工作流** [`.github/workflows/release.yml`](.github/workflows/release.yml)（`Release Build`）自動遞增 `vXX.XX.XX` 並產生全平台產物、GHCR 映像與 `SHA256SUMS.txt`。
- **全部 Rust 原始碼補充中文註解**，並將服務端整合為單一 `aurora-server`（`PROTOCOL_VERSION = 7`）。

---

## 文件

| 檔案 | 說明 |
| --- | --- |
| [docs/USER_GUIDE.md](docs/USER_GUIDE.md) | 使用者操作手冊 |
| [docs/PROTOCOL.md](docs/PROTOCOL.md) | 協定契約 |
| [docs/SECURITY.md](docs/SECURITY.md) | 安全模型 |
| [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) | 架構設計 |
| [docs/ARCHITECTURE_V2.md](docs/ARCHITECTURE_V2.md) | V2 低延遲架構與重構方案 |
| [docs/DEPLOYMENT.md](docs/DEPLOYMENT.md) | 部署與 TLS |
| [docs/PACKAGING.md](docs/PACKAGING.md) | 打包與產物矩陣 |
| [docs/PLATFORM.md](docs/PLATFORM.md) | 平台支援 |
| [docs/ROADMAP.md](docs/ROADMAP.md) | 路線圖 |
| [docs/TESTING.md](docs/TESTING.md) | 測試與驗收 |
| [aurora-server/README.md](aurora-server/README.md) | 服務端模組說明 |
| [aurora-client/README.md](aurora-client/README.md) | 用戶端模組說明 |

---

## 授權

專案計畫採用非商業授權：允許個人學習、研究與非商業使用；商業使用、託管服務或再散布須取得另行書面許可。目前 Cargo 中繼資料仍為 `license = "MIT"`，且倉庫尚無 `LICENSE` 檔案；正式發布前須補齊授權文字並與本說明一致。
