# Aurora Desk

<p align="center">🌐 <b>语言 / Language</b>：<a href="README.md">简体中文</a> · <a href="README.en.md">English</a> · <a href="README.zh-TW.md">繁體中文</a> · <a href="README.ja.md">日本語</a> · <a href="README.ko.md">한국어</a> · <a href="README.ru.md">Русский</a> · <a href="README.es.md">Español</a> · <a href="README.fr.md">Français</a> · <a href="README.de.md">Deutsch</a> · <a href="README.pt-BR.md">Português</a></p>

Aurora Desk es un proyecto de escritorio remoto cifrado de extremo a extremo escrito en **Rust**. Su objetivo es reunir **Conectar**, **Permitir control (Host)**, **Ajustes** y **Ayuda** en una sola aplicación de escritorio. `0.1.0` completa un flujo loopback real en Windows: emparejamiento por relay, captura de pantalla, envío JPEG, visualización, inyección de teclado/ratón y rechazo de contraseña errónea. El servidor es un único binario, `aurora-server` (relay WebSocket + consola `/admin` + cliente WASM `/app` + rendezvous/STUN UDP P2P integrado). Los fotogramas priorizan P2P y retroceden automáticamente al relay si falla.

<p>
  <img alt="Release Build" src="https://github.com/shuying-code/aurora-desk/actions/workflows/release.yml/badge.svg">
  <img alt="Rust" src="https://img.shields.io/badge/rust-1.89%2B-orange">
  <img alt="Platform" src="https://img.shields.io/badge/platform-Windows%20%7C%20macOS%20%7C%20Linux%20%7C%20Android%20%7C%20Web%20PWA-2f6fed">
  <img alt="License" src="https://img.shields.io/badge/license-Non--Commercial%20(planned)%20%7C%20Cargo%3A%20MIT-yellow">
  <img alt="Release" src="https://img.shields.io/github/v/release/shuying-code/aurora-desk?display_name=tag">
</p>

> [!WARNING]
> No es una versión de producción. La validación real en hardware solo se ha completado en Windows; macOS y Linux siguen sin verificar.

> [!NOTE]
> El repositorio es un **Cargo Workspace paralelo de 11 miembros**, con comentarios en chino en todo el código Rust y un único workflow `.github/workflows/release.yml`. Véase [docs/ARCHITECTURE_V2.md](docs/ARCHITECTURE_V2.md), [aurora-server/README.md](aurora-server/README.md) y [aurora-client/README.md](aurora-client/README.md).

---

## Por qué elegir Aurora Desk

- **Cifrado E2E real (relay zero-trust)**: `Noise_XXpsk3_25519_ChaChaPoly_BLAKE2s` con PSK derivado mediante Argon2id; `aurora-server` solo reenvía texto cifrado.
- **Servidor en un solo binario + cliente web**: WS relay, rendezvous/STUN UDP P2P, `/admin` y `/app` (WASM) sin BD ni CDN externos.
- **P2P primero con respaldo automático**: tras el hole punching UDP, el vídeo viaja por QUIC + Noise; ante fallo o 5 s sin datos, vuelve al relay.
- **Workspace paralelo de 11 crates**: `aurora-proto` no depende de `tokio`/`quinn` y es compatible con WASM.
- **Actualizaciones parciales de baja latencia**: captura continua WGC en Windows, diferencias de bloques 64×64 (`FrameRect`), contrapresión de un solo fotograma, panel web local y bandeja del sistema.

---

## Funciones

- **GUI de 4 páginas**: Conectar, Compartir, Ajustes y Ayuda (manuales offline integrados); estilo Aurora Glass (`Nebula / Mica / Solid`).
- **Captura y parches**: `xcap` (WGC en Windows), `FrameChunk` / `FrameRect` con bloques 64×64 (fotograma completo si >65%) y resincronización cada 300 parches.
- **Múltiples clientes**: hasta 1 puesto de control + 3 de visualización (handshakes Noise independientes).
- **Doble pila IPv4/IPv6 y reconexión**: sondeo paralelo, heartbeat de 30 s y backoff exponencial.
- **Canal de vídeo de baja latencia**: entre clientes nativos de la misma versión el vídeo normal usa marcador de 1 byte en claro (entrada, portapapeles, archivos y Winlogon siempre cifrados con Noise; `AURORA_SECURE_VIDEO=1` fuerza cifrado total).
- **Consola `/admin` y cliente `/app`**: cookie `HttpOnly + SameSite=Strict` (30 min); WASM Noise en navegador (solo relay).
- **Panel web local**: `http://127.0.0.1:17865/` (token de un solo uso), `Ctrl+Alt+Shift+A` para mostrar/ocultar; cerrar la ventana oculta a la bandeja.
- **Portapapeles y archivos**: texto (12 KiB) y PNG (4096×4096 / 4 MiB); transferencia de archivos de escritorio hasta 4 GiB (fragmentos 60 KiB, `FileDigest` SHA-256, cuota 16 GiB).
- **Grabación, bloqueo y bandeja**: `--record <DIR>` (MJPEG), bloqueo por 5/10/20 fallos en 10 min → 1/5/30 min (`AURORA_HOST_LOCKOUT=off`), bandeja y `--hidden`.
- **Pendiente**: audio, portapapeles de archivos, cuentas/directorio, backend de aprobación, TURN, validación NAT pública, firma/notarización/autoactualización.

---

## Stack tecnológico y arquitectura

| Capa | Tecnología |
| --- | --- |
| Async / red | `tokio 1`, `tokio-tungstenite 0.30`, `quinn 0.11.12` (QUIC + `rustls-ring`) |
| Servidor Web / WS | `axum 0.8` (`ws`), `subtle 2.6`, estáticos / PWA integrados |
| Cripto / protocolo | `snow 0.10.2`, `argon2 0.5`, `sha2 0.10`, `zeroize 1.9`, `bincode 1.3` |
| GUI / render | `eframe 0.31.1` / `egui 0.31.1`, `wgpu 24.0` (DX12, respaldo `glow`) |
| Captura / entrada | `xcap 0.9.11`, `mozjpeg 0.10`, `zune-jpeg 0.4.14`, `fast_image_resize 6`, `enigo 0.6.1`, FFmpeg H.264 opcional |
| Web / móvil / Docker | `aurora-web-core` (WASM), `aurora-android` (APK), `docker/Dockerfile` & `Dockerfile.release` |

```mermaid
flowchart LR
    C["Controller GUI / Android"] -->|"WebSocket"| R["aurora-server (relay + P2P)"]
    B["Browser /app (WASM)"] -->|"WebSocket Noise"| R
    H["Host (xcap + enigo)"] -->|"WebSocket"| R
    C <-->|"Noise_XXpsk3"| H
    C <==>|"QUIC over UDP + Noise"| H
```

11 miembros: `crates/aurora-proto`, `crates/aurora-p2p`, `aurora-server/web-core`, `aurora-server`, `aurora-client-core`, `aurora-video`, `aurora-viewer`, `aurora-host`, `aurora-ui`, `aurora-client`, `aurora-android`.

### Por qué dividir por Crate — paralelismo multi-crate en Cargo Workspace

**Por qué paralelismo multi-crate en Cargo Workspace (el más común y con mayor ROI)**

La unidad de concurrencia y caché incremental de Cargo es el **Crate** (no cada `.rs`). Dentro de un solo Crate, el chequeo de tipos, borrow-checking y expansión de proc-macros son monohilo, y una sola edición invalida todo el Crate. Un DAG ancho y plano permite compilar Crates descendientes en paralelo en cuanto el `.rmeta` superior está listo (sin esperar a LLVM codegen). Junto con `default-members`, `[target.'cfg(...)'.dependencies]` y perfiles escalonados (`[profile.dev]` con `debug = "line-tables-only"` y deps `opt-level = 2`, `[profile.release-fast]`, `[profile.release]` con `thin LTO` / `lto = "thin"`), se aceleran tanto la iteración diaria como los lanzamientos.

**Por qué `aurora-desk` se divide exactamente en estos 11 Crates**

El antiguo monolito `aurora-client` de 1.25 MB (`app_controller.rs`: 299 KB / 7,017 líneas) mezclaba 5 stacks pesados con doble enlazado `bin`/`cdylib`, y `aurora-common` ataba el protocolo puro a `quinn`/`tokio`. División en 11 Crates (`default-members = ["aurora-server", "aurora-client"]`):

```mermaid
flowchart BT
    subgraph L0["L0: Base sin tokio / GUI (1-2s .rmeta)"]
        PROTO["aurora-proto<br/>compatible con WASM"]
        CC["aurora-client-core<br/>Settings / UiSnapshot / UiCommand"]
    end

    subgraph L1["L1: Capa paralela multinúcleo de 5 vías"]
        P2P["aurora-p2p<br/>quinn / STUN"]
        WEB["aurora-web-core<br/>WASM cdylib"]
        VID["aurora-video<br/>wgpu / mozjpeg"]
        HOST["aurora-host<br/>xcap / enigo / Win32"]
        UI["aurora-ui<br/>383 KB puro egui"]
    end

    subgraph L2["L2: Librería viewer compartida y 3 objetivos"]
        SRV["aurora-server<br/>bin · default-members"]
        VWR["aurora-viewer<br/>escritorio + Android compartido"]
        CLI["aurora-client<br/>bin + UAC build.rs · sin cdylib · default-members"]
        AND["aurora-android<br/>cdylib: aurora_client_lib · omite Host/Axum/bandeja"]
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

| Capa / Crate | Dependencias pesadas aisladas o frontera | Beneficio directo |
| --- | --- | --- |
| `crates/aurora-proto` | Cero `tokio`/`quinn`, compatible con WASM | `.rmeta` en 1–2s; compartido por servidor, escritorio y `aurora-web-core` |
| `crates/aurora-p2p` | `quinn`, rendezvous, STUN/NAT punch, transporte dual-stack | Aísla QUIC del protocolo y de WASM |
| `aurora-server/web-core` | `cdylib` WASM de navegador, reutiliza `crates/aurora-proto` | Compilación web mínima e independiente |
| `aurora-server` | Relay WS + P2P integrado + `/admin` + `/app` `bin` | Sin dependencias de GUI, captura ni vídeo |
| `crates/aurora-client-core` | Config, `Settings`, DTOs, contratos `UiSnapshot`/`UiCommand` | Rompe ciclos `model <-> video/clipboard` para compilar `aurora-p2p`, `aurora-video`, `aurora-host` y `aurora-ui` en paralelo de 5 vías |
| `crates/aurora-video` | `wgpu 24` / `mozjpeg` / `fast_image_resize` / D3D11 / FFmpeg H.264 | Cambios de UI/red omiten GPU y códecs |
| `crates/aurora-viewer` | `ControllerSession`, archivos, portapapeles, cursor | Compartido por escritorio y Android |
| `crates/aurora-host` | Solo escritorio: `xcap`, `enigo`, escritorio seguro Win32, `HostSession`, grabación | Excluido en Android y WASM |
| `crates/aurora-ui` | 383 KB de UI pura en `egui` | Iteración de interfaz muy rápida sin deps pesadas |
| `aurora-client` | `bin` puro de escritorio (`aurora-client` y `aurora-smoke`), CLI, bandeja, Axum local, `build.rs` UAC de Windows, sin `cdylib` | Elimina el doble enlazado `bin`/`cdylib` |
| `crates/aurora-android` | `cdylib` puro de Android (`aurora_client_lib`), omite `aurora-host`/`axum`/bandeja | Compilaciones NDK limpias y ligeras |

**Ventajas incrementales y multiplataforma**

- Editar `crates/aurora-ui` (383 KB puro `egui`) solo recompila `aurora-ui` y el enlazado ligero, omitiendo `wgpu`/`mozjpeg`/`xcap`/`quinn`.
- Cambios en `crates/aurora-proto` emiten `.rmeta` en ~1–2s y habilitan paralelismo inmediato aguas abajo sin esperar a LLVM codegen.
- `default-members = ["aurora-server", "aurora-client"]` evita compilar WASM y Android en escritorio; `aurora-client` elimina `cdylib` y `aurora-android` omite `aurora-host`/`axum`/bandeja.
- Perfiles `[profile.dev]` (`debug = "line-tables-only"`, deps `opt-level = 2`), `[profile.release-fast]` y `[profile.release]` (`thin LTO` / `lto = "thin"`) equilibran agilidad y rendimiento final.

---

## Consola, cliente web y panel local

- `/admin` (y `/`): actualización cada 3 s con códigos de sesión, IPs, duración, estadísticas P2P y acceso a `/app`.
- `/app`: cliente WASM del mismo origen (probado en Edge/Firefox en Windows; Safari sin probar).
- `http://127.0.0.1:17865/`: panel local solo loopback.

Las credenciales de admin (`AURORA_ADMIN_USERNAME` / `AURORA_ADMIN_PASSWORD`) son independientes de la contraseña del host. Reconstruir WASM: `scripts/build-web-core.ps1`.

---

## Plataformas soportadas

| Plataforma | Captura | Entrada | Estado |
| --- | --- | --- | --- |
| Windows 10/11 (x64 / ARM64 exp.) | `xcap` (WGC) | `enigo` | ✅ Verificado en hardware real |
| macOS (Universal) | Grabación de pantalla | Accesibilidad | ⚠️ Compilación CI, sin probar |
| Linux X11 (x64/arm64/armv7/musl) | Ruta existente | Ruta existente | ⚠️ Compilación CI, sin probar |
| Linux Wayland | Requiere portal | Limitado | ❌ No implementado |
| Android (arm64-v8a / armeabi-v7a) | — (control) | Táctil | ⚠️ APK CI (`aurora-android`) |
| Web PWA (`/app`) | — (control) | Ratón/teclado | ✅ Edge / Firefox (Windows) |

En Windows, la elevación UAC única instala `aurora-secure-service.exe` en `%ProgramFiles%\Aurora Desk` (`--uninstall` para desinstalar) para pantallas de bloqueo/UAC. Véase [docs/PLATFORM.md](docs/PLATFORM.md).

---

## Compilación

Requiere Rust **1.89+** (`edition = "2021"`). Miembros por defecto: `aurora-server`, `aurora-client`.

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

## Artefactos precompilados / multiplataforma

- **Releases**: <https://github.com/shuying-code/aurora-desk/releases>
- **Workflow unificado**: [`.github/workflows/release.yml`](.github/workflows/release.yml) (`Release Build`) — Windows, macOS Universal, Linux (x64/musl/arm64/armv7), Android APK, Web PWA, imagen Docker multi-arquitectura GHCR y `SHA256SUMS.txt`.

```bash
docker pull ghcr.io/shuying-code/aurora-desk/aurora-server:latest
docker run --rm -p 8765:8765 -p 8765:8765/udp \
  -e AURORA_ADMIN_PASSWORD='<contraseña-admin-fuerte>' \
  ghcr.io/shuying-code/aurora-desk/aurora-server:latest
# Desde código fuente: docker build -t aurora-server -f docker/Dockerfile .
```

---

## Uso

```powershell
$env:AURORA_BIND = '127.0.0.1:18765'; $env:AURORA_P2P_BIND = '127.0.0.1:18766'
$env:AURORA_ADMIN_PASSWORD = '<contraseña-admin-fuerte>'
cargo run -p aurora-server --offline

aurora-server probe --server 127.0.0.1:18766 --code 123456789 --role host --timeout 10
'<contraseña-emparejamiento>' | cargo run -p aurora-client --offline -- host --relay ws://127.0.0.1:18765 --password-stdin --fps 30
cargo run -p aurora-client --offline
```

Registros en Windows: `%APPDATA%\AuroraDesk\logs\aurora-client.log`. Más detalles en [docs/USER_GUIDE.md](docs/USER_GUIDE.md).

---

## Configuración

| Variable | Descripción |
| --- | --- |
| `AURORA_BIND` / `AURORA_MAX_ROOMS` | Dirección HTTP/WS (`0.0.0.0:8765`) y límite de salas (`4096`) |
| `AURORA_TRUST_PROXY` / `AURORA_ALLOWED_ORIGINS` | Cabeceras proxy confiables y lista Origin de WS |
| `AURORA_ADMIN_USERNAME` / `AURORA_ADMIN_PASSWORD` / `AURORA_ADMIN_CONFIG` | Credenciales admin y ruta persistente |
| `AURORA_P2P_ENABLED` / `AURORA_P2P_BIND` / `AURORA_P2P_MAX_ROOMS` / `AURORA_P2P_ROOM_TTL_SECS` | P2P UDP integrado (`0.0.0.0:8765`) |
| `AURORA_RENDERER` / `AURORA_VSYNC` | `wgpu`/`glow` y VSync |
| `AURORA_SECURE_VIDEO` / `AURORA_HOST_LOCKOUT` / `AURORA_AUTO_P2P` | Cifrado total, bloqueo, auto-P2P |
| `AURORA_FFMPEG` / `AURORA_H264_GOP` / `AURORA_H264_MAX_BITRATE` | Ruta FFmpeg y ajuste H.264 |
| `AURORA_START_PAGE` / `AURORA_MASK_SECRETS` / `RUST_LOG` | Página inicial, enmascarado y nivel de log |

---

## Directorios de datos

| Plataforma | Rutas |
| --- | --- |
| Windows | `%APPDATA%\AuroraDesk\logs\aurora-client.log`, servicio `%ProgramFiles%\Aurora Desk` |
| macOS | `~/Library/Application Support`, LaunchAgent |
| Linux | `$XDG_CONFIG_HOME` / `$XDG_STATE_HOME`, XDG `.desktop` |
| Archivos | `--receive-dir` / `--share-dir`, `.aurora-part-*`, cuota 16 GiB, reserva 512 MiB |

---

## Resumen de API

| Método | Ruta | Auth | Uso |
| --- | --- | --- | --- |
| `GET` | `/`, `/admin`, `/app` | Público | Consola admin / cliente WASM |
| `GET` | `/health`, `/api/info`, `/api/status` | Público | Salud, versión (`PROTOCOL_VERSION = 7`) y métricas |
| `GET` / `POST` | `/api/admin/session`, `/api/admin/login`, `/api/admin/logout`, `/api/admin/change-password` | Según ruta | Sesión admin (HttpOnly Cookie) |
| `GET` | `/api/admin/overview` | Cookie admin | Salas, códigos, IPs y estadísticas P2P |
| `GET` | `/ws` | Emparejamiento + Noise | Señalización y tráfico cifrado |
| `GET` | `/assets/{name}`, `/assets/icons/{name}`, `/manifest.webmanifest`, `/sw.js`, `/favicon.ico` | Público | Recursos estáticos y PWA |

Panel local (`127.0.0.1`): `GET /`, `/assets/app.css`, `/assets/app.js`, `/api/snapshot`, `/api/frame`, `POST /api/command`. P2P UDP en `8765/udp`.

---

## Estructura del proyecto

```text
aurora-desk/
├─ Cargo.toml                     # Workspace de 11 miembros
├─ README.md                      # + 9 traducciones
├─ start-server.bat
├─ crates/                        # aurora-proto / p2p / client-core / video / viewer / host / ui / android
├─ aurora-server/                 # Servidor + assets/ + web-core/ + README.md
├─ aurora-client/                 # Escritorio + aurora-smoke + README.md
├─ docker/                        # Dockerfile / Dockerfile.release
├─ scripts/                       # Scripts de compilación
├─ docs/                          # Documentación
└─ .github/workflows/release.yml  # Workflow Release Build unificado
```

---

## Verificación

- `2026-12-09` (Windows 11 `10.0.26200`, Rust `1.97.1`): `cargo check`, `cargo test` (206 pruebas), `cargo fmt --check`, `cargo build --release` superados.
- Loopback Windows verificado: captura (`1280×720` / `1600×900`), parches, entrada, reconexión, P2P (registro histórico), Edge/Firefox `/admin` y `/app`, archivos y panel local.
- Seguridad: el relay no descifra `payload`, pero sirve WASM `/app` del mismo origen; use siempre `wss://` y `AURORA_TRUST_PROXY=1`. Véase [docs/SECURITY.md](docs/SECURITY.md).

---

## Preguntas frecuentes (FAQ)

- **¿Se necesita un servidor P2P aparte?** No; está integrado en `aurora-server` en `8765/udp` (`AURORA_P2P_ENABLED=0` para desactivar).
- **¿Por qué cerrar la ventana no termina el proceso?** Se oculta en la bandeja (`Ctrl+Alt+Shift+A` para mostrar); use «Salir completamente».
- **¿Recomendaciones para exposición pública?** Proxy inverso TLS (`wss://`), `AURORA_BIND=127.0.0.1:8765`, `AURORA_TRUST_PROXY=1` y `AURORA_ADMIN_PASSWORD` fuerte.

---

## Incidencias y sugerencias (Issues)

<https://github.com/shuying-code/aurora-desk/issues/new/choose> (**no publique contraseñas, PSK, códigos ni claves**). Vulnerabilidades: [docs/SECURITY.md](docs/SECURITY.md).

---

## Resumen de cambios

- **Cargo Workspace paralelo de 11 crates**.
- **Workflow unificado** [`.github/workflows/release.yml`](.github/workflows/release.yml) (`Release Build`) con tags `vXX.XX.XX`, GHCR y `SHA256SUMS.txt`.
- **Comentarios en chino en el código Rust** y servidor unificado `aurora-server` (`PROTOCOL_VERSION = 7`).

---

## Documentación

| Archivo | Descripción |
| --- | --- |
| [docs/USER_GUIDE.md](docs/USER_GUIDE.md) | Guía de usuario |
| [docs/PROTOCOL.md](docs/PROTOCOL.md) | Contrato del protocolo |
| [docs/SECURITY.md](docs/SECURITY.md) | Modelo de seguridad |
| [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) | Arquitectura |
| [docs/ARCHITECTURE_V2.md](docs/ARCHITECTURE_V2.md) | Arquitectura V2 |
| [docs/DEPLOYMENT.md](docs/DEPLOYMENT.md) | Despliegue y TLS |
| [docs/PACKAGING.md](docs/PACKAGING.md) | Empaquetado |
| [docs/PLATFORM.md](docs/PLATFORM.md) | Soporte de plataformas |
| [docs/ROADMAP.md](docs/ROADMAP.md) | Hoja de ruta |
| [docs/TESTING.md](docs/TESTING.md) | Pruebas y verificación |
| [aurora-server/README.md](aurora-server/README.md) | Módulo servidor |
| [aurora-client/README.md](aurora-client/README.md) | Módulo cliente |

---

## Licencia

Licencia no comercial planificada: uso personal, aprendizaje e investigación permitidos; el uso comercial, alojamiento o redistribución requieren permiso escrito separado. Los metadatos de Cargo aún indican `license = "MIT"` y no existe archivo `LICENSE`; deberá completarse antes de una publicación formal.
