# Aurora Desk

<p align="center">🌐 <b>语言 / Language</b>：<a href="README.md">简体中文</a> · <a href="README.en.md">English</a> · <a href="README.zh-TW.md">繁體中文</a> · <a href="README.ja.md">日本語</a> · <a href="README.ko.md">한국어</a> · <a href="README.ru.md">Русский</a> · <a href="README.es.md">Español</a> · <a href="README.fr.md">Français</a> · <a href="README.de.md">Deutsch</a> · <a href="README.pt-BR.md">Português</a></p>

Aurora Desk ist ein Ende-zu-Ende-verschlüsseltes Remote-Desktop-Projekt in **Rust**. Ziel ist eine einzelne Desktop-App mit den Bereichen **Verbinden**, **Freigabe (Host)**, **Einstellungen** und **Hilfe**. `0.1.0` hat unter Windows einen echten Loopback-Durchlauf erfolgreich abgeschlossen: Relay-Pairing, Bildschirmaufnahme, JPEG-Übertragung, Anzeige, Tastatur-/Maus-Eingabe und Ablehnung falscher Passwörter. Der Server besteht aus einem einzelnen Binary `aurora-server` (WebSocket-Relay + `/admin`-Konsole + eingebetteter WASM-Client `/app` + integrierter UDP-P2P-Rendezvous/STUN). Die Bilddaten bevorzugen P2P und fallen bei Fehlern automatisch auf das Relay zurück.

<p>
  <img alt="Release Build" src="https://github.com/shuying-code/aurora-desk/actions/workflows/release.yml/badge.svg">
  <img alt="Rust" src="https://img.shields.io/badge/rust-1.89%2B-orange">
  <img alt="Platform" src="https://img.shields.io/badge/platform-Windows%20%7C%20macOS%20%7C%20Linux%20%7C%20Android%20%7C%20Web%20PWA-2f6fed">
  <img alt="License" src="https://img.shields.io/badge/license-Non--Commercial%20(planned)%20%7C%20Cargo%3A%20MIT-yellow">
  <img alt="Release" src="https://img.shields.io/github/v/release/shuying-code/aurora-desk?display_name=tag">
</p>

> [!WARNING]
> Kein Produktions-Release. Echte Hardware-Validierung erfolgte bisher nur unter Windows; macOS und Linux sind ungetestet.

> [!NOTE]
> Das Repository ist als **paralleler Cargo Workspace mit 11 Mitgliedern** aufgebaut, mit chinesischen Zeilenkommentaren im Rust-Code und einem einheitlichen Workflow `.github/workflows/release.yml`. Siehe [docs/ARCHITECTURE_V2.md](docs/ARCHITECTURE_V2.md), [aurora-server/README.md](aurora-server/README.md) und [aurora-client/README.md](aurora-client/README.md).

---

## Warum Aurora Desk

- **Echte E2E-Verschlüsselung (Zero-Trust-Relay)**: `Noise_XXpsk3_25519_ChaChaPoly_BLAKE2s` mit per Argon2id abgeleitetem PSK; `aurora-server` leitet nur Geheimtext weiter.
- **Einzelnes Server-Binary + Web-Client**: WS-Relay, UDP-P2P-Rendezvous/STUN, `/admin` und `/app` (WASM) ohne Datenbank oder externes CDN.
- **P2P zuerst + automatischer Fallback**: nach UDP-Hole-Punching überträgt QUIC + Noise die Frames; bei Ausfall oder 5 s Stille erfolgt automatischer Relay-Fallback.
- **11-Crate-Workspace**: `aurora-proto` ohne `tokio`/`quinn`, WASM-kompatibel.
- **Teil-Updates mit geringer Latenz**: kontinuierliches Windows WGC, 64×64-Kachel-Diffs (`FrameRect`), Ein-Frame-Backpressure, lokale Browser-Workbench und System-Tray.

---

## Funktionen

- **4-Seiten-GUI**: Verbinden, Freigabe, Einstellungen, Hilfe (Offline-Handbücher integriert), Aurora Glass (`Nebula / Mica / Solid`).
- **Aufnahme & Patches**: `xcap` (WGC unter Windows), `FrameChunk` / `FrameRect` 64×64 (Vollbild ab >65 %), Resync alle 300 Teil-Frames.
- **Mehrere Clients**: 1 Steuerplatz + 3 Zuschauerplätze (eigene Noise-Handshakes).
- **IPv4/IPv6 & Reconnect**: paralleles Probing, 30 s Heartbeat, exponentieller Backoff.
- **Schneller Video-Pfad**: 1-Byte-Marker für normale Frames zwischen nativen Clients derselben Version (Eingaben, Zwischenablage, Dateien & Winlogon immer Noise-verschlüsselt; `AURORA_SECURE_VIDEO=1` erzwingt Vollverschlüsselung).
- **Konsole `/admin` & Client `/app`**: `HttpOnly + SameSite=Strict`-Cookie (30 Min.), WASM-Noise im Browser (nur Relay).
- **Lokale Browser-Workbench**: `http://127.0.0.1:17865/` (Einmal-Token), `Ctrl+Alt+Shift+A` zum Ein-/Ausblenden; Schließen verbirgt in den Tray.
- **Zwischenablage & Dateien**: Text (12 KiB) & PNG (4096×4096 / 4 MiB); Desktop-Dateiübertragung bis 4 GiB (60 KiB Chunks, `FileDigest` SHA-256, 16 GiB Quote).
- **Aufnahme, Lockout & Tray**: `--record <DIR>` (MJPEG), Sperre bei 5/10/20 Fehlversuchen in 10 Min. → 1/5/30 Min. (`AURORA_HOST_LOCKOUT=off`), Tray & `--hidden`.
- **Noch nicht enthalten**: Audio, Datei-Zwischenablage, Konten/Geräteverzeichnis, Freigabe-Backend, TURN, öffentlicher NAT-Test, Signierung/Notarisierung/Auto-Update.

---

## Tech-Stack und Architektur

| Schicht | Technologie |
| --- | --- |
| Async / Netz | `tokio 1`, `tokio-tungstenite 0.30`, `quinn 0.11.12` (QUIC + `rustls-ring`) |
| Server Web / WS | `axum 0.8` (`ws`), `subtle 2.6`, eingebettete Assets / PWA |
| Krypto / Protokoll | `snow 0.10.2`, `argon2 0.5`, `sha2 0.10`, `zeroize 1.9`, `bincode 1.3` |
| GUI / Rendering | `eframe 0.31.1` / `egui 0.31.1`, `wgpu 24.0` (DX12, `glow`-Fallback) |
| Aufnahme / Eingabe | `xcap 0.9.11`, `mozjpeg 0.10`, `zune-jpeg 0.4.14`, `fast_image_resize 6`, `enigo 0.6.1`, optional FFmpeg H.264 |
| Web / Mobil / Docker | `aurora-web-core` (WASM), `aurora-android` (APK), `docker/Dockerfile` & `Dockerfile.release` |

```mermaid
flowchart LR
    C["Controller GUI / Android"] -->|"WebSocket"| R["aurora-server (relay + P2P)"]
    B["Browser /app (WASM)"] -->|"WebSocket Noise"| R
    H["Host (xcap + enigo)"] -->|"WebSocket"| R
    C <-->|"Noise_XXpsk3"| H
    C <==>|"QUIC over UDP + Noise"| H
```

11 Mitglieder: `crates/aurora-proto`, `crates/aurora-p2p`, `aurora-server/web-core`, `aurora-server`, `aurora-client-core`, `aurora-video`, `aurora-viewer`, `aurora-host`, `aurora-ui`, `aurora-client`, `aurora-android`.

### Warum nach Crate aufteilen — Cargo Workspace Multi-Crate-Parallelität

**Warum Cargo Workspace Multi-Crate-Parallelität (am weitesten verbreitet, höchster ROI)**

Die Parallelisierungs- und inkrementelle Cache-Einheit von Cargo ist das **Crate** (nicht einzelne `.rs`-Dateien). Innerhalb eines einzelnen Crates laufen Typprüfung, Borrow-Checker und Proc-Macro-Expansion single-threaded, und eine kleine Änderung invalidiert das gesamte Crate. Ein breiter, flacher DAG lässt nachgelagerte Crates parallel kompilieren, sobald `.rmeta`-Metadaten vorliegen (ohne auf LLVM-Codegen zu warten). Zusammen mit `default-members`, `[target.'cfg(...)'.dependencies]` und abgestuften Profilen (`[profile.dev]` mit `debug = "line-tables-only"` und Deps `opt-level = 2`, `[profile.release-fast]`, `[profile.release]` mit `thin LTO` / `lto = "thin"`) bleiben Build-Zeiten niedrig.

**Warum `aurora-desk` exakt in diese 11 Crates aufgeteilt ist**

Früher vermischte der 1.25 MB große `aurora-client`-Monolith (`app_controller.rs`: 299 KB / 7,017 Zeilen) 5 schwere Stacks samt `bin`/`cdylib`-Doppellinking, während `aurora-common` reines Protokoll an `quinn`/`tokio` band. Mit `default-members = ["aurora-server", "aurora-client"]`:

```mermaid
flowchart BT
    subgraph L0["L0: Basis ohne tokio / GUI (1-2s .rmeta)"]
        PROTO["aurora-proto<br/>WASM-kompatibel"]
        CC["aurora-client-core<br/>Settings / UiSnapshot / UiCommand"]
    end

    subgraph L1["L1: 5-fach parallele Multicore-Schicht"]
        P2P["aurora-p2p<br/>quinn / STUN"]
        WEB["aurora-web-core<br/>WASM cdylib"]
        VID["aurora-video<br/>wgpu / mozjpeg"]
        HOST["aurora-host<br/>xcap / enigo / Win32"]
        UI["aurora-ui<br/>383 KB reines egui"]
    end

    subgraph L2["L2: Geteilte Viewer-Lib und 3 Ziele"]
        SRV["aurora-server<br/>bin · default-members"]
        VWR["aurora-viewer<br/>Desktop + Android geteilt"]
        CLI["aurora-client<br/>bin + UAC build.rs · kein cdylib · default-members"]
        AND["aurora-android<br/>cdylib: aurora_client_lib · ohne Host/Axum/Tray"]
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

| Schicht / Crate | Isolierte schwere Deps / Grenze | Direkter Nutzen |
| --- | --- | --- |
| `crates/aurora-proto` | Null `tokio`/`quinn`, WASM-kompatibel | `.rmeta` in 1–2s; geteilt von Server, Desktop und `aurora-web-core` |
| `crates/aurora-p2p` | `quinn`, Rendezvous, STUN/NAT-Punch, Dual-Stack-Transport | Trennt QUIC von Protokoll und WASM |
| `aurora-server/web-core` | Browser-WASM-`cdylib`, nutzt `crates/aurora-proto` | Schlanker, unabhängiger Web-Build |
| `aurora-server` | WS-Relay + integriertes P2P + `/admin` + `/app` Server-`bin` | Ohne GUI-, Capture- oder Codec-Abhängigkeiten |
| `crates/aurora-client-core` | Config, `Settings`, DTOs, `UiSnapshot`/`UiCommand`-Verträge | Bricht `model <-> video/clipboard`-Zyklen auf für 5-fach paralleles Bauen von `aurora-p2p`, `aurora-video`, `aurora-host` und `aurora-ui` |
| `crates/aurora-video` | `wgpu 24` / `mozjpeg` / `fast_image_resize` / D3D11 / FFmpeg H.264 | UI-/Netzwerk-Änderungen überspringen GPU & Codecs |
| `crates/aurora-viewer` | `ControllerSession`, Dateien, Zwischenablage, Cursor | Gemeinsam für Desktop und Android |
| `crates/aurora-host` | Nur Desktop: `xcap`, `enigo`, Win32 Secure Desktop, `HostSession`, Aufnahme | Aus Android und WASM ausgeschlossen |
| `crates/aurora-ui` | 383 KB reine `egui`-UI-Bibliothek | Sekundenschnelle UI-Iteration ohne schwere Deps |
| `aurora-client` | Reines Desktop-`bin` (`aurora-client` & `aurora-smoke`), CLI, Tray, lokales Axum, Windows-UAC-`build.rs`, kein `cdylib` | Eliminiert `bin`/`cdylib`-Doppellinking |
| `crates/aurora-android` | Reines Android-`cdylib` (`aurora_client_lib`), ohne `aurora-host`/`axum`/Tray | Schlanke NDK-Builds ohne Desktop-Stack |

**Inkrementelle & plattformübergreifende Vorteile**

- Änderungen an `crates/aurora-ui` (383 KB reines `egui`) bauen nur `aurora-ui` plus dünnes Linken neu und überspringen `wgpu`/`mozjpeg`/`xcap`/`quinn`.
- Änderungen an `crates/aurora-proto` liefern `.rmeta` in ~1–2s und starten nachgelagerte Crates sofort parallel ohne Warten auf LLVM-Codegen.
- `default-members = ["aurora-server", "aurora-client"]` spart WASM und Android bei Desktop-Builds; `aurora-client` verzichtet auf `cdylib`, `aurora-android` auf `aurora-host`/`axum`/Tray.
- Profile `[profile.dev]` (`debug = "line-tables-only"`, Deps `opt-level = 2`), `[profile.release-fast]` und `[profile.release]` (`thin LTO` / `lto = "thin"`) verbinden Tempo und Release-Qualität.

---

## Konsole, Browser-Client & lokale Workbench

- `/admin` (und `/`): 3 s Polling, Sitzungscodes, IPs, Dauer, P2P-Statistiken und direkter Sprung zu `/app`.
- `/app`: Same-Origin-WASM-Client (Edge/Firefox unter Windows getestet; Safari ungetestet).
- `http://127.0.0.1:17865/`: lokale Workbench nur auf Loopback.

Admin-Zugangsdaten (`AURORA_ADMIN_USERNAME` / `AURORA_ADMIN_PASSWORD`) sind getrennt vom Host-Pairing-Passwort. WASM neu bauen: `scripts/build-web-core.ps1`.

---

## Unterstützte Plattformen

| Plattform | Aufnahme | Eingabe | Status |
| --- | --- | --- | --- |
| Windows 10/11 (x64 / ARM64 exp.) | `xcap` (WGC) | `enigo` | ✅ Auf echter Hardware validiert |
| macOS (Universal) | Bildschirmaufnahme | Bedienungshilfen | ⚠️ CI-Build, ungetestet |
| Linux X11 (x64/arm64/armv7/musl) | Codepfad vorhanden | Codepfad vorhanden | ⚠️ CI-Build, ungetestet |
| Linux Wayland | Portal nötig | Eingeschränkt | ❌ Nicht implementiert |
| Android (arm64-v8a / armeabi-v7a) | — (Steuerung) | Touch | ⚠️ CI-APK (`aurora-android`) |
| Web PWA (`/app`) | — (Steuerung) | Maus/Tastatur | ✅ Edge / Firefox (Windows) |

Unter Windows installiert die einmalige UAC-Abfrage `aurora-secure-service.exe` unter `%ProgramFiles%\Aurora Desk` (`--uninstall` zum Entfernen) für Sperrbildschirm/UAC. Siehe [docs/PLATFORM.md](docs/PLATFORM.md).

---

## Kompilieren

Erfordert Rust **1.89+** (`edition = "2021"`). Standard-Mitglieder: `aurora-server`, `aurora-client`.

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

## Vorgefertigte Artefakte / Multi-Plattform

- **Releases**: <https://github.com/shuying-code/aurora-desk/releases>
- **Einheitlicher Workflow**: [`.github/workflows/release.yml`](.github/workflows/release.yml) (`Release Build`) — Windows, macOS Universal, Linux (x64/musl/arm64/armv7), Android APK, Web PWA, Multi-Arch-Docker-Image GHCR und `SHA256SUMS.txt`.

```bash
docker pull ghcr.io/shuying-code/aurora-desk/aurora-server:latest
docker run --rm -p 8765:8765 -p 8765:8765/udp \
  -e AURORA_ADMIN_PASSWORD='<starkes-admin-passwort>' \
  ghcr.io/shuying-code/aurora-desk/aurora-server:latest
# Aus Quelltext: docker build -t aurora-server -f docker/Dockerfile .
```

---

## Nutzung

```powershell
$env:AURORA_BIND = '127.0.0.1:18765'; $env:AURORA_P2P_BIND = '127.0.0.1:18766'
$env:AURORA_ADMIN_PASSWORD = '<starkes-admin-passwort>'
cargo run -p aurora-server --offline

aurora-server probe --server 127.0.0.1:18766 --code 123456789 --role host --timeout 10
'<pairing-passwort>' | cargo run -p aurora-client --offline -- host --relay ws://127.0.0.1:18765 --password-stdin --fps 30
cargo run -p aurora-client --offline
```

Windows-Logs: `%APPDATA%\AuroraDesk\logs\aurora-client.log`. Details in [docs/USER_GUIDE.md](docs/USER_GUIDE.md).

---

## Konfiguration

| Variable | Beschreibung |
| --- | --- |
| `AURORA_BIND` / `AURORA_MAX_ROOMS` | HTTP/WS-Bind (`0.0.0.0:8765`) und Raumlimit (`4096`) |
| `AURORA_TRUST_PROXY` / `AURORA_ALLOWED_ORIGINS` | Proxy-Header vertrauen / WS-Origin-Liste |
| `AURORA_ADMIN_USERNAME` / `AURORA_ADMIN_PASSWORD` / `AURORA_ADMIN_CONFIG` | Admin-Daten und Persistenzpfad |
| `AURORA_P2P_ENABLED` / `AURORA_P2P_BIND` / `AURORA_P2P_MAX_ROOMS` / `AURORA_P2P_ROOM_TTL_SECS` | Integriertes UDP-P2P (`0.0.0.0:8765`) |
| `AURORA_RENDERER` / `AURORA_VSYNC` | `wgpu`/`glow` und VSync |
| `AURORA_SECURE_VIDEO` / `AURORA_HOST_LOCKOUT` / `AURORA_AUTO_P2P` | Vollverschlüsselung, Sperre, Auto-P2P |
| `AURORA_FFMPEG` / `AURORA_H264_GOP` / `AURORA_H264_MAX_BITRATE` | FFmpeg-Pfad und H.264-Optionen |
| `AURORA_START_PAGE` / `AURORA_MASK_SECRETS` / `RUST_LOG` | Startseite, Maskierung und Log-Level |

---

## Arbeits- und Datenverzeichnisse

| Plattform | Pfade |
| --- | --- |
| Windows | `%APPDATA%\AuroraDesk\logs\aurora-client.log`, Dienst `%ProgramFiles%\Aurora Desk` |
| macOS | `~/Library/Application Support`, LaunchAgent |
| Linux | `$XDG_CONFIG_HOME` / `$XDG_STATE_HOME`, XDG `.desktop` |
| Dateien | `--receive-dir` / `--share-dir`, `.aurora-part-*`, 16 GiB Quote, 512 MiB Reserve |

---

## API-Übersicht

| Methode | Pfad | Auth | Zweck |
| --- | --- | --- | --- |
| `GET` | `/`, `/admin`, `/app` | Öffentlich | Admin-Konsole / WASM-Client |
| `GET` | `/health`, `/api/info`, `/api/status` | Öffentlich | Health, Protokoll (`PROTOCOL_VERSION = 7`) und Kennzahlen |
| `GET` / `POST` | `/api/admin/session`, `/api/admin/login`, `/api/admin/logout`, `/api/admin/change-password` | Je Route | Admin-Sitzung (HttpOnly Cookie) |
| `GET` | `/api/admin/overview` | Admin-Cookie | Räume, Codes, IPs und P2P-Statistiken |
| `GET` | `/ws` | Pairing + Noise | Signalisierung & Geheimtext |
| `GET` | `/assets/{name}`, `/assets/icons/{name}`, `/manifest.webmanifest`, `/sw.js`, `/favicon.ico` | Öffentlich | Statische Assets & PWA |

Lokale Workbench (`127.0.0.1`): `GET /`, `/assets/app.css`, `/assets/app.js`, `/api/snapshot`, `/api/frame`, `POST /api/command`. UDP-P2P auf `8765/udp`.

---

## Projektstruktur

```text
aurora-desk/
├─ Cargo.toml                     # Workspace mit 11 Mitgliedern
├─ README.md                      # + 9 Übersetzungen
├─ start-server.bat
├─ crates/                        # aurora-proto / p2p / client-core / video / viewer / host / ui / android
├─ aurora-server/                 # Server + assets/ + web-core/ + README.md
├─ aurora-client/                 # Desktop + aurora-smoke + README.md
├─ docker/                        # Dockerfile / Dockerfile.release
├─ scripts/                       # Build-Skripte
├─ docs/                          # Dokumentation
└─ .github/workflows/release.yml  # Einheitlicher Release Build Workflow
```

---

## Verifizierung

- `2026-12-09` (Windows 11 `10.0.26200`, Rust `1.97.1`): `cargo check`, `cargo test` (206 bestanden), `cargo fmt --check`, `cargo build --release` bestanden.
- Windows-Loopback geprüft: Aufnahme (`1280×720` / `1600×900`), Patches, Eingabe, Reconnect, P2P (historisch), Edge/Firefox `/admin` & `/app`, Dateien und lokale Workbench.
- Sicherheit: Das Relay kann `payload` nicht entschlüsseln, liefert aber `/app` WASM aus derselben Origin aus. Öffentlich immer `wss://` und `AURORA_TRUST_PROXY=1` nutzen. Siehe [docs/SECURITY.md](docs/SECURITY.md).

---

## FAQ

- **Wird ein separater P2P-Server benötigt?** Nein, in `aurora-server` auf `8765/udp` integriert (`AURORA_P2P_ENABLED=0` deaktiviert ihn).
- **Warum läuft die App nach dem Schließen weiter?** Sie wird in den Tray ausgeblendet (`Ctrl+Alt+Shift+A` zeigt sie wieder); vollständig beenden über „Vollständig beenden“.
- **Hinweise für den öffentlichen Betrieb?** TLS-Reverse-Proxy (`wss://`), `AURORA_BIND=127.0.0.1:8765`, `AURORA_TRUST_PROXY=1` und starkes `AURORA_ADMIN_PASSWORD`.

---

## Probleme melden (Issues)

<https://github.com/shuying-code/aurora-desk/issues/new/choose> (**keine Passwörter, PSKs, Sitzungscodes oder Schlüssel posten**). Sicherheitsmeldungen: [docs/SECURITY.md](docs/SECURITY.md).

---

## Änderungsübersicht

- **Paralleler 11-Crate Cargo Workspace**.
- **Einheitlicher Workflow** [`.github/workflows/release.yml`](.github/workflows/release.yml) (`Release Build`) mit `vXX.XX.XX`-Tags, GHCR und `SHA256SUMS.txt`.
- **Chinesische Zeilenkommentare im Rust-Code** und konsolidierter `aurora-server` (`PROTOCOL_VERSION = 7`).

---

## Dokumentation

| Datei | Inhalt |
| --- | --- |
| [docs/USER_GUIDE.md](docs/USER_GUIDE.md) | Benutzerhandbuch |
| [docs/PROTOCOL.md](docs/PROTOCOL.md) | Protokollvertrag |
| [docs/SECURITY.md](docs/SECURITY.md) | Sicherheitsmodell |
| [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) | Architektur |
| [docs/ARCHITECTURE_V2.md](docs/ARCHITECTURE_V2.md) | V2-Architektur |
| [docs/DEPLOYMENT.md](docs/DEPLOYMENT.md) | Deployment & TLS |
| [docs/PACKAGING.md](docs/PACKAGING.md) | Paketierung |
| [docs/PLATFORM.md](docs/PLATFORM.md) | Plattformunterstützung |
| [docs/ROADMAP.md](docs/ROADMAP.md) | Roadmap |
| [docs/TESTING.md](docs/TESTING.md) | Tests & Abnahme |
| [aurora-server/README.md](aurora-server/README.md) | Server-Modul |
| [aurora-client/README.md](aurora-client/README.md) | Client-Modul |

---

## Lizenz

Geplante nicht-kommerzielle Lizenz: Persönliches Lernen, Forschung und nicht-kommerzielle Nutzung erlaubt; kommerzielle Nutzung, Hosting oder Weiterverbreitung erfordern eine gesonderte schriftliche Genehmigung. Die Cargo-Metadaten führen derzeit noch `license = "MIT"`, und es existiert keine `LICENSE`-Datei im Repository; vor einem offiziellen Release muss der Lizenztext ergänzt werden.
