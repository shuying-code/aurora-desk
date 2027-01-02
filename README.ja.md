# Aurora Desk

<p align="center">🌐 <b>语言 / Language</b>：<a href="README.md">简体中文</a> · <a href="README.en.md">English</a> · <a href="README.zh-TW.md">繁體中文</a> · <a href="README.ja.md">日本語</a> · <a href="README.ko.md">한국어</a> · <a href="README.ru.md">Русский</a> · <a href="README.es.md">Español</a> · <a href="README.fr.md">Français</a> · <a href="README.de.md">Deutsch</a> · <a href="README.pt-BR.md">Português</a></p>

Aurora Desk は **Rust** で書かれたエンドツーエンド暗号化リモートデスクトッププロジェクトです。単一のデスクトップアプリに「リモート接続」「操作を許可」「設定」「ヘルプ」を集約します。`0.1.0` では Windows ローカル環境で中継ペアリング、画面キャプチャ、JPEG 転送、表示、キーボード/マウス注入、誤パスワード拒否のループバック検証を完了しています。サーバーは単一バイナリ `aurora-server`（WebSocket リレー + 同一オリジン管理コンソール + 内蔵 WASM ブラウザクライアント + 内蔵 UDP P2P rendezvous/STUN）で動作し、画面データ面は P2P を優先して失敗時にリレーへ自動フォールバックします。

<p>
  <img alt="Release Build" src="https://github.com/shuying-code/aurora-desk/actions/workflows/release.yml/badge.svg">
  <img alt="Rust" src="https://img.shields.io/badge/rust-1.89%2B-orange">
  <img alt="Platform" src="https://img.shields.io/badge/platform-Windows%20%7C%20macOS%20%7C%20Linux%20%7C%20Android%20%7C%20Web%20PWA-2f6fed">
  <img alt="License" src="https://img.shields.io/badge/license-Non--Commercial%20(planned)%20%7C%20Cargo%3A%20MIT-yellow">
  <img alt="Release" src="https://img.shields.io/github/v/release/shuying-code/aurora-desk?display_name=tag">
</p>

> [!WARNING]
> 本番向けリリースではありません。実機検証は Windows のみで完了しており、macOS / Linux は未検証です。

> [!NOTE]
> リポジトリは **11 メンバーの並列 Cargo Workspace** へ分割済みで、Rust ソースへの中国語コメント追加および統一ワークフロー `.github/workflows/release.yml` への統合が完了しています。詳細は [docs/ARCHITECTURE_V2.md](docs/ARCHITECTURE_V2.md)、[aurora-server/README.md](aurora-server/README.md)、[aurora-client/README.md](aurora-client/README.md) を参照してください。

---

## Aurora Desk を選ぶ理由

- **真のエンドツーエンド暗号化（ゼロトラスト中継）**：`Noise_XXpsk3_25519_ChaChaPoly_BLAKE2s` と Argon2id 由来の PSK を使用し、`aurora-server` は暗号文のみを転送します。
- **単一バイナリサーバー + ブラウザ直結**：WS リレー、UDP P2P rendezvous/STUN、`/admin` コンソール、`/app` WASM クライアントを 1 プロセスに統合。外部 DB や CDN は不要です。
- **P2P 優先 + 自動リレーフォールバック**：UDP ホールパンチ後は QUIC + Noise で送信し、失敗または 5 秒無通信でリレーへ自動切替。
- **11-Crate 並列ワークスペース**：`aurora-proto` は `tokio`/`quinn` 非依存で WASM 互換。デスクトップ・Android・サーバーの境界が明確です。
- **低遅延な差分更新**：Windows WGC 連続キャプチャ、64×64 タイル差分（`FrameRect`）、単一フレーム飛行中のバックプレッシャー、静止画ゼロトラフィック、ローカルブラウザワークベンチ、システムトレイに対応。

---

## 機能

- **4 画面デスクトップ GUI**：「接続」「共有（ホスト）」「設定」「ヘルプ」（オフライン文書内蔵）。Aurora Glass デザイン（`Nebula / Mica / Solid`、Windows 11 DWM Mica 対応）。
- **画面キャプチャと差分更新**：`xcap`（Windows WGC 優先）。64×64 タイル差分で部分フレーム送信（65% 超で全フレーム）、300 フレーム毎に全フレーム再同期。
- **複数クライアント席**：最新 host + relay で 1 制御席 + 3 閲覧席に対応（各接続が独立 Noise ハンドシェイク）。
- **IPv4/IPv6 デュアルスタック & 再接続**：並列プローブで最速経路を選択。認証後 30 秒ハートビートと指数バックオフ再接続。
- **低遅延ネイティブ映像チャネル**：同バージョンネイティブ同士で通常映像を 1 バイト識別子付き平文高速経路で送信可能（入力・クリップボード・ファイルと Windows ロック画面は常に Noise 暗号化）。`AURORA_SECURE_VIDEO=1` で全暗号化強制。
- **管理コンソール `/admin` & ブラウザ端 `/app`**：30 分スライディング `HttpOnly + SameSite=Strict` Cookie。`/app` はブラウザ内 WASM で Noise 暗号化（リレーのみ対応）。
- **ローカルブラウザワークベンチ**：`http://127.0.0.1:17865/`（ワンタイムトークン自動注入）。`Ctrl+Alt+Shift+A` で表示/非表示、ウィンドウを閉じてもバックグラウンド継続。
- **クリップボード・ファイル転送**：テキスト（12 KiB）・PNG 画像（4096×4096 / 4 MiB）双方向同期。デスクトップ間ファイル転送は最大 4 GiB（60 KiB チャンク、`FileDigest` SHA-256 検証、16 GiB 既定クォータ）。
- **ローカル録画・ロックアウト・トレイ**：`--record <DIR>` MJPEG 録画、誤パスワード 5/10/20 回（10 分）→ 1/5/30 分ロック（`AURORA_HOST_LOCKOUT=off`）、トレイと `--hidden` 自動起動。
- **未実装**：音声転送、ファイルクリップボード、複数ユーザー/端末台帳、承認バックエンド、TURN、公衆 NAT 検証、署名・公証・自動更新。

---

## 技術スタックとアーキテクチャ

| 層 | 技術 |
| --- | --- |
| 非同期 / 通信 | `tokio 1`、`tokio-tungstenite 0.30`、`quinn 0.11.12`（QUIC + `rustls-ring`） |
| サーバー Web / WS | `axum 0.8`（`ws`）、`subtle 2.6`、同一オリジン静的配信 / PWA |
| 暗号 / プロトコル | `snow 0.10.2`、`argon2 0.5`、`sha2 0.10`、`zeroize 1.9`、`bincode 1.3` |
| GUI / 描画 | `eframe 0.31.1` / `egui 0.31.1`、`wgpu 24.0`（DX12、`glow` フォールバック） |
| キャプチャ / 入力 | `xcap 0.9.11`、`mozjpeg 0.10`、`zune-jpeg 0.4.14`、`fast_image_resize 6`、`enigo 0.6.1`、任意 FFmpeg H.264 |
| Web / Mobile / Container | `aurora-web-core`（WASM）、`aurora-android`（APK）、`docker/Dockerfile` & `Dockerfile.release` |

```mermaid
flowchart LR
    C["Controller GUI / Android"] -->|"WebSocket"| R["aurora-server (relay + P2P)"]
    B["Browser /app (WASM)"] -->|"WebSocket Noise"| R
    H["Host (xcap + enigo)"] -->|"WebSocket"| R
    C <-->|"Noise_XXpsk3"| H
    C <==>|"QUIC over UDP + Noise"| H
```

11 メンバー：`crates/aurora-proto`、`crates/aurora-p2p`、`aurora-server/web-core`、`aurora-server`、`crates/aurora-client-core`、`crates/aurora-video`、`crates/aurora-viewer`、`crates/aurora-host`、`crates/aurora-ui`、`aurora-client`、`aurora-android`。

### なぜ Crate 単位で分割するか —— Cargo Workspace マルチ Crate 並列ビルド

**Cargo Workspace マルチ Crate 並列ビルドの理由（最も一般的で ROI 最大）**

Cargo の並列化と増分キャッシュの単位は `.rs` ファイルではなく **Crate** です。単一 Crate 内では型検査・借用検査・proc-macro 展開がシングルスレッドで走り、1 行の編集で Crate 全体が無効化されます。広くフラットな DAG に分割すると、上流の `.rmeta` が出力された時点で LLVM codegen を待たずに下流 Crate を並列コンパイルできます。さらに `default-members`、`[target.'cfg(...)'.dependencies]`、段階的プロファイル（`[profile.dev]` の `debug = "line-tables-only"` + 依存 `opt-level = 2`、`[profile.release-fast]`、`[profile.release]` の `thin LTO` / `lto = "thin"`）を組み合わせることでビルド時間を最小化します。

**`aurora-desk` をこの 11 Crate に分割する理由**

旧 `aurora-client` モノリス（1.25 MB、`app_controller.rs` 299 KB / 7,017 行）は 5 つの重いスタックと `bin`/`cdylib` 二重リンクを抱え、旧 `aurora-common` は純プロトコルを `quinn`/`tokio` に結合していました。`default-members = ["aurora-server", "aurora-client"]` の 11 Crate 構成で次のように分離しています。

```mermaid
flowchart BT
    subgraph L0["L0: tokio / GUI ゼロ基盤（1-2s .rmeta）"]
        PROTO["aurora-proto<br/>WASM 対応"]
        CC["aurora-client-core<br/>Settings / UiSnapshot / UiCommand"]
    end

    subgraph L1["L1: 5 並列マルチコア層"]
        P2P["aurora-p2p<br/>quinn / STUN"]
        WEB["aurora-web-core<br/>WASM cdylib"]
        VID["aurora-video<br/>wgpu / mozjpeg"]
        HOST["aurora-host<br/>xcap / enigo / Win32"]
        UI["aurora-ui<br/>383 KB 純 egui"]
    end

    subgraph L2["L2: 共有ビューア lib と 3 配布ターゲット"]
        SRV["aurora-server<br/>bin · default-members"]
        VWR["aurora-viewer<br/>デスクトップ + Android 共有"]
        CLI["aurora-client<br/>bin + UAC build.rs · cdylib なし · default-members"]
        AND["aurora-android<br/>cdylib: aurora_client_lib · Host/Axum/トレイ除外"]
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

| レイヤー / Crate | 分離した重い依存 / 境界 | 直接的メリット |
| --- | --- | --- |
| `crates/aurora-proto` | `tokio`/`quinn` ゼロ、WASM 対応 | 1–2s で `.rmeta` 出力、サーバー・デスクトップ・`aurora-web-core` で共有 |
| `crates/aurora-p2p` | `quinn`、rendezvous、STUN/NAT パンチ、デュアルスタック通信 | プロトコル変更から QUIC を隔離し WASM から除外 |
| `aurora-server/web-core` | ブラウザ WASM `cdylib`、`crates/aurora-proto` を再利用 | デスクトップ/サーバーから独立した軽量 WASM ビルド |
| `aurora-server` | WS リレー + 内蔵 P2P + `/admin` + `/app` サーバー `bin` | GUI・キャプチャ・映像依存を完全に排除 |
| `crates/aurora-client-core` | 設定、`Settings`、DTO、`UiSnapshot`/`UiCommand` 契約 | `model <-> video/clipboard` 循環依存を解消し `aurora-p2p`/`aurora-video`/`aurora-host`/`aurora-ui` を 5 並列ビルド |
| `crates/aurora-video` | `wgpu 24` / `mozjpeg` / `fast_image_resize` / D3D11 / FFmpeg H.264 | UI や通信の変更時に重い描画・コーデックをスキップ |
| `crates/aurora-viewer` | `ControllerSession`、ファイル転送、クリップボード、カーソル | デスクトップと Android で共有 |
| `crates/aurora-host` | デスクトップ専用：`xcap`、`enigo`、Win32 セキュアデスクトップ、`HostSession`、録画 | Android / WASM から除外 |
| `crates/aurora-ui` | 383 KB の純 `egui` UI ライブラリ | 重い依存ゼロで UI 変更を高速再ビルド |
| `aurora-client` | デスクトップ純 `bin`（`aurora-client` & `aurora-smoke`）、CLI、トレイ、ローカル Axum コンソール、Windows UAC `build.rs`、`cdylib` なし | `bin`/`cdylib` 二重リンクを解消 |
| `crates/aurora-android` | Android 純 `cdylib`（`aurora_client_lib`）、`aurora-host`/`axum`/トレイを除外 | デスクトップ専用依存を含めない軽量 NDK ビルド |

**増分・クロスターゲットビルドの効果**

- `crates/aurora-ui`（383 KB 純 `egui`）の編集時は `aurora-ui` と薄いリンクのみ再ビルドし、`wgpu`/`mozjpeg`/`xcap`/`quinn` をスキップ。
- `crates/aurora-proto` の変更は約 1–2s で `.rmeta` を出力し、LLVM codegen 待ちなしで下流を並列化。
- `default-members = ["aurora-server", "aurora-client"]` で日常のデスクトップビルドから WASM と Android を除外し、`aurora-client` は `cdylib` なし、`aurora-android` は `aurora-host`/`axum`/トレイなし。
- `[profile.dev]`（`debug = "line-tables-only"` + 依存 `opt-level = 2`）、`[profile.release-fast]`、`[profile.release]`（`thin LTO` / `lto = "thin"`）で開発速度と配布品質を両立。

---

## 管理コンソール・ブラウザ端・ローカルワークベンチ

- `/admin`（または `/`）：3 秒ポーリングで稼働状態、セッションコード、接続元 IP、P2P 統計を表示し `/app` へワンクリック接続。
- `/app`：同一オリジン WASM クライアント（Windows Edge / Firefox 検証済み、Safari 未検証）。
- `http://127.0.0.1:17865/`：デスクトップクライアント内蔵のローカルワークベンチ（ループバック限定）。

管理者認証は `AURORA_ADMIN_USERNAME`（既定 `admin`）と `AURORA_ADMIN_PASSWORD` で設定（ホストのペアリングパスワードとは別）。WASM 再ビルドは `scripts/build-web-core.ps1`。

---

## 対応プラットフォーム

| プラットフォーム | キャプチャ | 入力注入 | 状態 |
| --- | --- | --- | --- |
| Windows 10/11（x64 / ARM64 実験） | `xcap`（WGC 優先） | `enigo` | ✅ 実機ループバック検証済み |
| macOS（Universal） | 画面収録権限 | アクセシビリティ権限 | ⚠️ CI ビルド、実機未検証 |
| Linux X11（x64/arm64/armv7/musl） | 実装済み | 実装済み | ⚠️ CI ビルド、実機未検証 |
| Linux Wayland | portal 必要 | 制限あり | ❌ 未実装 |
| Android（arm64-v8a / armeabi-v7a） | —（制御側） | タッチ操作 | ⚠️ CI APK（`aurora-android`） |
| Web PWA（`/app`） | —（制御側） | マウス/キーボード | ✅ Edge / Firefox 検証済み |

Windows では起動時の UAC 許可で `aurora-secure-service.exe` を `%ProgramFiles%\Aurora Desk` へ登録し（`--uninstall` で削除）、ロック画面・UAC 安全デスクトップに対応します。詳細は [docs/PLATFORM.md](docs/PLATFORM.md)。

---

## ビルド

Rust **1.89+**（`edition = "2021"`）が必要です。既定ビルド対象は `aurora-server` と `aurora-client`。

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

## 配布バイナリ / クロスプラットフォーム成果物

- **Releases**：<https://github.com/shuying-code/aurora-desk/releases>
- **統一ワークフロー**：[`.github/workflows/release.yml`](.github/workflows/release.yml)（`Release Build`）が Windows / macOS Universal / Linux（x64・musl・arm64・armv7）/ Android APK / Web PWA / GHCR 2 アーキテクチャ Docker イメージと `SHA256SUMS.txt` を生成します。

```bash
docker pull ghcr.io/shuying-code/aurora-desk/aurora-server:latest
docker run --rm -p 8765:8765 -p 8765:8765/udp \
  -e AURORA_ADMIN_PASSWORD='<strong-admin-password>' \
  ghcr.io/shuying-code/aurora-desk/aurora-server:latest
# ソースビルド: docker build -t aurora-server -f docker/Dockerfile .
```

---

## 使い方

```powershell
$env:AURORA_BIND = '127.0.0.1:18765'; $env:AURORA_P2P_BIND = '127.0.0.1:18766'
$env:AURORA_ADMIN_PASSWORD = '<strong-admin-password>'
cargo run -p aurora-server --offline

aurora-server probe --server 127.0.0.1:18766 --code 123456789 --role host --timeout 10
'<pairing-password>' | cargo run -p aurora-client --offline -- host --relay ws://127.0.0.1:18765 --password-stdin --fps 30
cargo run -p aurora-client --offline
```

Windows では `aurora-client.exe` は GUI サブシステムとして動作し、ログは `%APPDATA%\AuroraDesk\logs\aurora-client.log` に出力されます。詳細は [docs/USER_GUIDE.md](docs/USER_GUIDE.md)。

---

## 設定

| 環境変数 | 説明 |
| --- | --- |
| `AURORA_BIND` / `AURORA_MAX_ROOMS` | HTTP/WS バインド（既定 `0.0.0.0:8765`）と最大ルーム数（既定 `4096`） |
| `AURORA_TRUST_PROXY` / `AURORA_ALLOWED_ORIGINS` | リバースプロキシヘッダ信頼と WS Origin 許可リスト |
| `AURORA_ADMIN_USERNAME` / `AURORA_ADMIN_PASSWORD` / `AURORA_ADMIN_CONFIG` | 管理者資格情報と永続化パス |
| `AURORA_P2P_ENABLED` / `AURORA_P2P_BIND` / `AURORA_P2P_MAX_ROOMS` / `AURORA_P2P_ROOM_TTL_SECS` | 内蔵 UDP P2P の設定（既定 `0.0.0.0:8765`） |
| `AURORA_RENDERER` / `AURORA_VSYNC` | `wgpu`（既定）/`glow` 切替と垂直同期 |
| `AURORA_SECURE_VIDEO` / `AURORA_HOST_LOCKOUT` / `AURORA_AUTO_P2P` | 全映像暗号化、ロックアウト、自動 P2P |
| `AURORA_FFMPEG` / `AURORA_H264_GOP` / `AURORA_H264_MAX_BITRATE` | FFmpeg パスと H.264 調整 |
| `AURORA_START_PAGE` / `AURORA_MASK_SECRETS` / `RUST_LOG` | 初期ページ、秘密マスク、ログレベル |

---

## ワークスペースとデータディレクトリ

| プラットフォーム | パス |
| --- | --- |
| Windows | ログ `%APPDATA%\AuroraDesk\logs\aurora-client.log`、安全デスクトップ `%ProgramFiles%\Aurora Desk` |
| macOS | `~/Library/Application Support`、LaunchAgent |
| Linux | `$XDG_CONFIG_HOME` / `$XDG_STATE_HOME`、XDG `.desktop` |
| ファイル転送 | `--receive-dir` / `--share-dir`、`.aurora-part-*` 原子リネーム、既定 16 GiB クォータ / 512 MiB 空き予約 |

---

## API 概要

| メソッド | エンドポイント | 認証 | 説明 |
| --- | --- | --- | --- |
| `GET` | `/`、`/admin`、`/app` | 公開 | 管理コンソール / WASM クライアント |
| `GET` | `/health`、`/api/info`、`/api/status` | 公開 | ヘルス、プロトコル版（`PROTOCOL_VERSION = 7`）、集計状態 |
| `GET` / `POST` | `/api/admin/session`、`/api/admin/login`、`/api/admin/logout`、`/api/admin/change-password` | 個別 | 管理者セッション操作（HttpOnly Cookie） |
| `GET` | `/api/admin/overview` | 管理者 Cookie | オンラインルーム、コード、IP、P2P 統計 |
| `GET` | `/ws` | ペアリング + Noise | WebSocket シグナリング / 暗号文転送 |
| `GET` | `/assets/{name}`、`/assets/icons/{name}`、`/manifest.webmanifest`、`/sw.js`、`/favicon.ico` | 公開 | 同一オリジン静的資産 / PWA |

ローカルワークベンチ（`127.0.0.1`）：`GET /`、`/assets/app.css`、`/assets/app.js`、`/api/snapshot`、`/api/frame`、`POST /api/command`。UDP P2P は既定で `8765/udp`。

---

## プロジェクト構造

```text
aurora-desk/
├─ Cargo.toml                     # 11 メンバー Workspace
├─ README.md                      # + 9 言語 README
├─ start-server.bat
├─ crates/                        # aurora-proto / p2p / client-core / video / viewer / host / ui / android
├─ aurora-server/                 # サーバー + assets/ + web-core/ + README.md
├─ aurora-client/                 # デスクトップ + aurora-smoke + README.md
├─ docker/                        # Dockerfile / Dockerfile.release
├─ scripts/                       # ビルド・パッケージスクリプト
├─ docs/                          # 設計・運用ドキュメント
└─ .github/workflows/release.yml  # 統一 Release Build ワークフロー
```

---

## 検証

- `2026-12-09`（Windows 11 `10.0.26200`、Rust `1.97.1`）：`cargo check`、`cargo test`（206 件合格）、`cargo fmt --check`、`cargo build --release` がすべて合格。
- Windows ループバックにて画面取得（`1280×720` / `1600×900`）、差分更新、入力注入、再接続、P2P データ面（旧独立サーバー記録）、Edge/Firefox `/admin` & `/app`、管理者テイクオーバー、双方向ファイル転送、ローカルワークベンチを確認済み。
- セキュリティ境界：リレーは `payload` を復号できませんが `/app` の WASM は同一オリジン配信のため、公衆公開時は `wss://` と `AURORA_TRUST_PROXY=1` を設定してください。詳細は [docs/SECURITY.md](docs/SECURITY.md)。

---

## よくある質問（FAQ）

- **P2P サーバーは別途必要ですか？** 不要です。`aurora-server` に UDP `8765` で内蔵されています（`AURORA_P2P_ENABLED=0` で無効化可能）。
- **ウィンドウを閉じても終了しないのはなぜ？** トレイに格納されローカルワークベンチが継続します（`Ctrl+Alt+Shift+A` で復帰）。完全終了は「徹底退出」を実行してください。
- **公衆公開時の注意点は？** Caddy/Nginx で TLS（`wss://`）を終端し、`AURORA_BIND=127.0.0.1:8765`・`AURORA_TRUST_PROXY=1`・強力な `AURORA_ADMIN_PASSWORD` を設定してください。

---

## 問題報告（Issues）

<https://github.com/shuying-code/aurora-desk/issues/new/choose>（パスワード・PSK・セッションコード・秘密鍵は絶対に含めないでください）。脆弱性報告は [docs/SECURITY.md](docs/SECURITY.md) を参照してください。

---

## 更新概要

- **11-Crate 並列 Cargo Workspace** への分割と境界整理。
- **統一ワークフロー** [`.github/workflows/release.yml`](.github/workflows/release.yml)（`Release Build`）による自動タグ採番・マルチプラットフォーム配信・GHCR イメージ・`SHA256SUMS.txt`。
- **全 Rust ソースの中国語コメント化** および `aurora-server` 単一プロセス統合（`PROTOCOL_VERSION = 7`）。

---

## ドキュメント

| ファイル | 内容 |
| --- | --- |
| [docs/USER_GUIDE.md](docs/USER_GUIDE.md) | ユーザーガイド |
| [docs/PROTOCOL.md](docs/PROTOCOL.md) | プロトコル仕様 |
| [docs/SECURITY.md](docs/SECURITY.md) | セキュリティモデル |
| [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) | アーキテクチャ設計 |
| [docs/ARCHITECTURE_V2.md](docs/ARCHITECTURE_V2.md) | V2 低遅延アーキテクチャ |
| [docs/DEPLOYMENT.md](docs/DEPLOYMENT.md) | デプロイと TLS |
| [docs/PACKAGING.md](docs/PACKAGING.md) | パッケージング |
| [docs/PLATFORM.md](docs/PLATFORM.md) | プラットフォーム対応 |
| [docs/ROADMAP.md](docs/ROADMAP.md) | ロードマップ |
| [docs/TESTING.md](docs/TESTING.md) | テストと検証 |
| [aurora-server/README.md](aurora-server/README.md) | サーバーモジュール説明 |
| [aurora-client/README.md](aurora-client/README.md) | クライアントモジュール説明 |

---

## ライセンス

非商用ライセンスを予定しています（個人学習・研究・非商用利用を許可し、商用利用・ホスティング・再配布は書面許可が必要）。現在 Cargo メタデータは `license = "MIT"` のままであり、リポジトリ内に `LICENSE` ファイルはありません。正式リリース前にライセンス本文を整備して一致させる必要があります。
