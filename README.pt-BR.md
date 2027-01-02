# Aurora Desk

<p align="center">🌐 <b>语言 / Language</b>：<a href="README.md">简体中文</a> · <a href="README.en.md">English</a> · <a href="README.zh-TW.md">繁體中文</a> · <a href="README.ja.md">日本語</a> · <a href="README.ko.md">한국어</a> · <a href="README.ru.md">Русский</a> · <a href="README.es.md">Español</a> · <a href="README.fr.md">Français</a> · <a href="README.de.md">Deutsch</a> · <a href="README.pt-BR.md">Português</a></p>

Aurora Desk é um projeto de área de trabalho remota com criptografia ponta a ponta escrito em **Rust**. Reúne **Conectar**, **Permitir controle (Host)**, **Configurações** e **Ajuda** em um único aplicativo desktop. A versão `0.1.0` validou um fluxo loopback real no Windows: pareamento via relay, captura de tela, envio JPEG, exibição, injeção de teclado/mouse e rejeição de senha incorreta. O servidor é um único binário `aurora-server` (relay WebSocket + console `/admin` + cliente WASM `/app` + rendezvous/STUN UDP P2P integrado). Os quadros priorizam P2P com retorno automático para relay em caso de falha.

<p>
  <img alt="Release Build" src="https://github.com/shuying-code/aurora-desk/actions/workflows/release.yml/badge.svg">
  <img alt="Rust" src="https://img.shields.io/badge/rust-1.89%2B-orange">
  <img alt="Platform" src="https://img.shields.io/badge/platform-Windows%20%7C%20macOS%20%7C%20Linux%20%7C%20Android%20%7C%20Web%20PWA-2f6fed">
  <img alt="License" src="https://img.shields.io/badge/license-Non--Commercial%20(planned)%20%7C%20Cargo%3A%20MIT-yellow">
  <img alt="Release" src="https://img.shields.io/github/v/release/shuying-code/aurora-desk?display_name=tag">
</p>

> [!WARNING]
> Não é uma versão de produção. A validação real em hardware ocorreu apenas no Windows; macOS e Linux ainda não foram testados.

> [!NOTE]
> O repositório é um **Cargo Workspace paralelo de 11 membros**, com comentários em chinês no código Rust e workflow unificado `.github/workflows/release.yml`. Veja [docs/ARCHITECTURE_V2.md](docs/ARCHITECTURE_V2.md), [aurora-server/README.md](aurora-server/README.md) e [aurora-client/README.md](aurora-client/README.md).

---

## Por que escolher o Aurora Desk

- **Criptografia E2E real (relay zero-trust)**: `Noise_XXpsk3_25519_ChaChaPoly_BLAKE2s` com PSK derivado via Argon2id; `aurora-server` encaminha apenas texto cifrado.
- **Servidor em binário único + cliente web**: relay WS, rendezvous/STUN UDP P2P, `/admin` e `/app` (WASM) sem banco de dados ou CDN externo.
- **P2P primeiro + fallback automático**: após hole punching UDP, os quadros trafegam via QUIC + Noise; em caso de falha ou 5 s sem dados, volta ao relay.
- **Workspace paralelo de 11 crates**: `aurora-proto` sem `tokio`/`quinn`, compatível com WASM.
- **Atualizações parciais de baixa latência**: captura contínua WGC no Windows, diffs de blocos 64×64 (`FrameRect`), contrapressão de 1 quadro, painel web local e bandeja do sistema.

---

## Recursos

- **GUI com 4 páginas**: Conectar, Compartilhar, Configurações e Ajuda (documentação offline embutida), estilo Aurora Glass (`Nebula / Mica / Solid`).
- **Captura e patches**: `xcap` (WGC no Windows), `FrameChunk` / `FrameRect` 64×64 (quadro inteiro se >65%) e ressincronização a cada 300 patches.
- **Múltiplos clientes**: 1 assento de controle + 3 de visualização (handshakes Noise independentes).
- **IPv4/IPv6 e reconexão**: sondagem paralela, heartbeat 30 s e backoff exponencial.
- **Canal de vídeo rápido nativo**: marcador de 1 byte para quadros normais entre clientes nativos da mesma versão (entrada, área de transferência, arquivos e Winlogon sempre cifrados com Noise; `AURORA_SECURE_VIDEO=1` força criptografia total).
- **Console `/admin` e cliente `/app`**: cookie `HttpOnly + SameSite=Strict` (30 min), cliente WASM Noise no navegador (somente relay).
- **Painel web local**: `http://127.0.0.1:17865/` (token único), `Ctrl+Alt+Shift+A` para exibir/ocultar; fechar a janela oculta para a bandeja.
- **Área de transferência e arquivos**: texto (12 KiB) e PNG (4096×4096 / 4 MiB); arquivos desktop até 4 GiB (blocos 60 KiB, `FileDigest` SHA-256, cota 16 GiB).
- **Gravação, bloqueio e bandeja**: `--record <DIR>` (MJPEG), bloqueio após 5/10/20 falhas em 10 min → 1/5/30 min (`AURORA_HOST_LOCKOUT=off`), bandeja e `--hidden`.
- **Não implementado**: áudio, área de transferência de arquivos, contas/diretório, backend de aprovação, TURN, validação NAT pública, assinatura/notarização/auto-update.

---

## Stack tecnológica e arquitetura

| Camada | Tecnologia |
| --- | --- |
| Async / rede | `tokio 1`, `tokio-tungstenite 0.30`, `quinn 0.11.12` (QUIC + `rustls-ring`) |
| Servidor Web / WS | `axum 0.8` (`ws`), `subtle 2.6`, estáticos / PWA embutidos |
| Cripto / protocolo | `snow 0.10.2`, `argon2 0.5`, `sha2 0.10`, `zeroize 1.9`, `bincode 1.3` |
| GUI / renderização | `eframe 0.31.1` / `egui 0.31.1`, `wgpu 24.0` (DX12, fallback `glow`) |
| Captura / entrada | `xcap 0.9.11`, `mozjpeg 0.10`, `zune-jpeg 0.4.14`, `fast_image_resize 6`, `enigo 0.6.1`, FFmpeg H.264 opcional |
| Web / mobile / Docker | `aurora-web-core` (WASM), `aurora-android` (APK), `docker/Dockerfile` & `Dockerfile.release` |

```mermaid
flowchart LR
    C["Controller GUI / Android"] -->|"WebSocket"| R["aurora-server (relay + P2P)"]
    B["Browser /app (WASM)"] -->|"WebSocket Noise"| R
    H["Host (xcap + enigo)"] -->|"WebSocket"| R
    C <-->|"Noise_XXpsk3"| H
    C <==>|"QUIC over UDP + Noise"| H
```

11 membros: `crates/aurora-proto`, `crates/aurora-p2p`, `aurora-server/web-core`, `aurora-server`, `aurora-client-core`, `aurora-video`, `aurora-viewer`, `aurora-host`, `aurora-ui`, `aurora-client`, `aurora-android`.

### Por que dividir por Crate — paralelismo multi-crate no Cargo Workspace

**Por que paralelismo multi-crate no Cargo Workspace (mais comum, maior ROI)**

A unidade de concorrência e cache incremental do Cargo é o **Crate** (não cada arquivo `.rs`). Em um único Crate, checagem de tipos, borrow-checking e expansão de proc-macros são single-threaded e uma edição invalida o Crate inteiro. Um DAG largo e plano permite compilar Crates downstream em paralelo assim que o `.rmeta` upstream é emitido (sem esperar o codegen do LLVM). Combinado com `default-members`, `[target.'cfg(...)'.dependencies]` e perfis em camadas (`[profile.dev]` com `debug = "line-tables-only"` e deps `opt-level = 2`, `[profile.release-fast]`, `[profile.release]` com `thin LTO` / `lto = "thin"`), os builds ficam muito mais rápidos.

**Por que o `aurora-desk` é dividido exatamente nestes 11 Crates**

Antes, o monólito `aurora-client` de 1.25 MB (`app_controller.rs`: 299 KB / 7,017 linhas) misturava 5 stacks pesadas com linkagem dupla `bin`/`cdylib`, e o `aurora-common` prendia o protocolo puro a `quinn`/`tokio`. Com `default-members = ["aurora-server", "aurora-client"]`:

```mermaid
flowchart BT
    subgraph L0["L0: Base sem tokio / GUI (1-2s .rmeta)"]
        PROTO["aurora-proto<br/>compatível com WASM"]
        CC["aurora-client-core<br/>Settings / UiSnapshot / UiCommand"]
    end

    subgraph L1["L1: Camada paralela multicore de 5 vias"]
        P2P["aurora-p2p<br/>quinn / STUN"]
        WEB["aurora-web-core<br/>WASM cdylib"]
        VID["aurora-video<br/>wgpu / mozjpeg"]
        HOST["aurora-host<br/>xcap / enigo / Win32"]
        UI["aurora-ui<br/>383 KB puro egui"]
    end

    subgraph L2["L2: Lib viewer compartilhada e 3 alvos"]
        SRV["aurora-server<br/>bin · default-members"]
        VWR["aurora-viewer<br/>desktop + Android compartilhado"]
        CLI["aurora-client<br/>bin + UAC build.rs · sem cdylib · default-members"]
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

| Camada / Crate | Deps pesadas isoladas / fronteira | Benefício direto |
| --- | --- | --- |
| `crates/aurora-proto` | Zero `tokio`/`quinn`, compatível com WASM | `.rmeta` em 1–2s; compartilhado por servidor, desktop e `aurora-web-core` |
| `crates/aurora-p2p` | `quinn`, rendezvous, STUN/NAT punch, transporte dual-stack | Isola QUIC do protocolo e do WASM |
| `aurora-server/web-core` | `cdylib` WASM de navegador, reutiliza `crates/aurora-proto` | Build web mínimo e desacoplado |
| `aurora-server` | Relay WS + P2P embutido + `/admin` + `/app` servidor `bin` | Sem dependências de GUI, captura ou vídeo |
| `crates/aurora-client-core` | Config, `Settings`, DTOs, contratos `UiSnapshot`/`UiCommand` | Quebra ciclos `model <-> video/clipboard` para compilar `aurora-p2p`, `aurora-video`, `aurora-host` e `aurora-ui` em paralelo de 5 vias |
| `crates/aurora-video` | `wgpu 24` / `mozjpeg` / `fast_image_resize` / D3D11 / FFmpeg H.264 | Mudanças de UI/rede pulam GPU e codecs |
| `crates/aurora-viewer` | `ControllerSession`, arquivos, área de transferência, cursor | Compartilhado por desktop e Android |
| `crates/aurora-host` | Apenas desktop: `xcap`, `enigo`, Win32 secure desktop, `HostSession`, gravação | Excluído do Android e WASM |
| `crates/aurora-ui` | 383 KB de UI pura em `egui` | Iteração rápida de UI sem deps pesadas |
| `aurora-client` | `bin` puro de desktop (`aurora-client` e `aurora-smoke`), CLI, bandeja, Axum local, `build.rs` UAC do Windows, sem `cdylib` | Elimina linkagem dupla `bin`/`cdylib` |
| `crates/aurora-android` | `cdylib` puro de Android (`aurora_client_lib`), omite `aurora-host`/`axum`/bandeja | Builds NDK enxutos sem código de desktop |

**Ganhos incrementais e multiplataforma**

- Editar `crates/aurora-ui` (383 KB puro `egui`) recompila só `aurora-ui` e o link fino, pulando `wgpu`/`mozjpeg`/`xcap`/`quinn`.
- Alterar `crates/aurora-proto` gera `.rmeta` em ~1–2s e libera paralelismo imediato downstream sem travar no codegen LLVM.
- `default-members = ["aurora-server", "aurora-client"]` evita WASM e Android no dia a dia; `aurora-client` remove `cdylib` e `aurora-android` omite `aurora-host`/`axum`/bandeja.
- Perfis `[profile.dev]` (`debug = "line-tables-only"`, deps `opt-level = 2`), `[profile.release-fast]` e `[profile.release]` (`thin LTO` / `lto = "thin"`) equilibram velocidade e performance final.

---

## Console, cliente web e painel local

- `/admin` (e `/`): atualização a cada 3 s, códigos de sessão, IPs, duração, estatísticas P2P e abertura direta de `/app`.
- `/app`: cliente WASM mesma origem (Edge/Firefox testados no Windows; Safari não testado).
- `http://127.0.0.1:17865/`: painel local apenas em loopback.

Credenciais admin (`AURORA_ADMIN_USERNAME` / `AURORA_ADMIN_PASSWORD`) são separadas da senha do host. Recompilar WASM: `scripts/build-web-core.ps1`.

---

## Plataformas suportadas

| Plataforma | Captura | Entrada | Status |
| --- | --- | --- | --- |
| Windows 10/11 (x64 / ARM64 exp.) | `xcap` (WGC) | `enigo` | ✅ Validado em hardware real |
| macOS (Universal) | Gravação de tela | Acessibilidade | ⚠️ Build CI, não verificado |
| Linux X11 (x64/arm64/armv7/musl) | Caminho presente | Caminho presente | ⚠️ Build CI, não verificado |
| Linux Wayland | Requer portal | Limitado | ❌ Não implementado |
| Android (arm64-v8a / armeabi-v7a) | — (controle) | Toque | ⚠️ APK CI (`aurora-android`) |
| Web PWA (`/app`) | — (controle) | Mouse/teclado | ✅ Edge / Firefox (Windows) |

No Windows, a elevação UAC única instala `aurora-secure-service.exe` em `%ProgramFiles%\Aurora Desk` (`--uninstall` para remover) para tela de bloqueio/UAC. Veja [docs/PLATFORM.md](docs/PLATFORM.md).

---

## Compilação

Requer Rust **1.89+** (`edition = "2021"`). Membros padrão: `aurora-server`, `aurora-client`.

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

## Artefatos pré-compilados / multiplataforma

- **Releases**: <https://github.com/shuying-code/aurora-desk/releases>
- **Workflow unificado**: [`.github/workflows/release.yml`](.github/workflows/release.yml) (`Release Build`) — Windows, macOS Universal, Linux (x64/musl/arm64/armv7), Android APK, Web PWA, imagem Docker multi-arch GHCR e `SHA256SUMS.txt`.

```bash
docker pull ghcr.io/shuying-code/aurora-desk/aurora-server:latest
docker run --rm -p 8765:8765 -p 8765:8765/udp \
  -e AURORA_ADMIN_PASSWORD='<senha-admin-forte>' \
  ghcr.io/shuying-code/aurora-desk/aurora-server:latest
# Do código-fonte: docker build -t aurora-server -f docker/Dockerfile .
```

---

## Uso

```powershell
$env:AURORA_BIND = '127.0.0.1:18765'; $env:AURORA_P2P_BIND = '127.0.0.1:18766'
$env:AURORA_ADMIN_PASSWORD = '<senha-admin-forte>'
cargo run -p aurora-server --offline

aurora-server probe --server 127.0.0.1:18766 --code 123456789 --role host --timeout 10
'<senha-pareamento>' | cargo run -p aurora-client --offline -- host --relay ws://127.0.0.1:18765 --password-stdin --fps 30
cargo run -p aurora-client --offline
```

Logs no Windows: `%APPDATA%\AuroraDesk\logs\aurora-client.log`. Veja [docs/USER_GUIDE.md](docs/USER_GUIDE.md).

---

## Configuração

| Variável | Descrição |
| --- | --- |
| `AURORA_BIND` / `AURORA_MAX_ROOMS` | Endereço HTTP/WS (`0.0.0.0:8765`) e limite de salas (`4096`) |
| `AURORA_TRUST_PROXY` / `AURORA_ALLOWED_ORIGINS` | Cabeçalhos de proxy confiáveis e allowlist Origin WS |
| `AURORA_ADMIN_USERNAME` / `AURORA_ADMIN_PASSWORD` / `AURORA_ADMIN_CONFIG` | Credenciais admin e arquivo persistente |
| `AURORA_P2P_ENABLED` / `AURORA_P2P_BIND` / `AURORA_P2P_MAX_ROOMS` / `AURORA_P2P_ROOM_TTL_SECS` | P2P UDP integrado (`0.0.0.0:8765`) |
| `AURORA_RENDERER` / `AURORA_VSYNC` | `wgpu`/`glow` e VSync |
| `AURORA_SECURE_VIDEO` / `AURORA_HOST_LOCKOUT` / `AURORA_AUTO_P2P` | Criptografia total, bloqueio, auto-P2P |
| `AURORA_FFMPEG` / `AURORA_H264_GOP` / `AURORA_H264_MAX_BITRATE` | Caminho FFmpeg e ajuste H.264 |
| `AURORA_START_PAGE` / `AURORA_MASK_SECRETS` / `RUST_LOG` | Página inicial, máscara e nível de log |

---

## Diretórios de dados

| Plataforma | Caminhos |
| --- | --- |
| Windows | `%APPDATA%\AuroraDesk\logs\aurora-client.log`, serviço `%ProgramFiles%\Aurora Desk` |
| macOS | `~/Library/Application Support`, LaunchAgent |
| Linux | `$XDG_CONFIG_HOME` / `$XDG_STATE_HOME`, XDG `.desktop` |
| Arquivos | `--receive-dir` / `--share-dir`, `.aurora-part-*`, cota 16 GiB, reserva 512 MiB |

---

## Visão geral da API

| Método | Rota | Auth | Uso |
| --- | --- | --- | --- |
| `GET` | `/`, `/admin`, `/app` | Público | Console admin / cliente WASM |
| `GET` | `/health`, `/api/info`, `/api/status` | Público | Saúde, versão (`PROTOCOL_VERSION = 7`) e métricas |
| `GET` / `POST` | `/api/admin/session`, `/api/admin/login`, `/api/admin/logout`, `/api/admin/change-password` | Por rota | Sessão admin (HttpOnly Cookie) |
| `GET` | `/api/admin/overview` | Cookie admin | Salas, códigos, IPs e estatísticas P2P |
| `GET` | `/ws` | Pareamento + Noise | Sinalização e dados cifrados |
| `GET` | `/assets/{name}`, `/assets/icons/{name}`, `/manifest.webmanifest`, `/sw.js`, `/favicon.ico` | Público | Estáticos e PWA |

Painel local (`127.0.0.1`): `GET /`, `/assets/app.css`, `/assets/app.js`, `/api/snapshot`, `/api/frame`, `POST /api/command`. P2P UDP em `8765/udp`.

---

## Estrutura do projeto

```text
aurora-desk/
├─ Cargo.toml                     # Workspace de 11 membros
├─ README.md                      # + 9 traduções
├─ start-server.bat
├─ crates/                        # aurora-proto / p2p / client-core / video / viewer / host / ui / android
├─ aurora-server/                 # Servidor + assets/ + web-core/ + README.md
├─ aurora-client/                 # Desktop + aurora-smoke + README.md
├─ docker/                        # Dockerfile / Dockerfile.release
├─ scripts/                       # Scripts de build
├─ docs/                          # Documentação
└─ .github/workflows/release.yml  # Workflow Release Build unificado
```

---

## Verificação

- `2026-12-09` (Windows 11 `10.0.26200`, Rust `1.97.1`): `cargo check`, `cargo test` (206 testes), `cargo fmt --check`, `cargo build --release` aprovados.
- Loopback Windows verificado: captura (`1280×720` / `1600×900`), patches, entrada, reconexão, P2P (histórico), Edge/Firefox `/admin` e `/app`, arquivos e painel local.
- Segurança: o relay não decifra `payload`, mas serve o WASM `/app` da mesma origem; use sempre `wss://` e `AURORA_TRUST_PROXY=1`. Veja [docs/SECURITY.md](docs/SECURITY.md).

---

## FAQ

- **Preciso de um servidor P2P separado?** Não, está embutido em `aurora-server` em `8765/udp` (`AURORA_P2P_ENABLED=0` desativa).
- **Por que fechar a janela não encerra o processo?** Ele se oculta na bandeja (`Ctrl+Alt+Shift+A` traz de volta); use «Sair completamente».
- **Cuidados para exposição pública?** Proxy reverso TLS (`wss://`), `AURORA_BIND=127.0.0.1:8765`, `AURORA_TRUST_PROXY=1` e `AURORA_ADMIN_PASSWORD` forte.

---

## Problemas e feedback (Issues)

<https://github.com/shuying-code/aurora-desk/issues/new/choose> (**nunca envie senhas, PSKs, códigos ou chaves**). Vulnerabilidades: [docs/SECURITY.md](docs/SECURITY.md).

---

## Resumo de atualizações

- **Cargo Workspace paralelo de 11 crates**.
- **Workflow unificado** [`.github/workflows/release.yml`](.github/workflows/release.yml) (`Release Build`) com tags `vXX.XX.XX`, GHCR e `SHA256SUMS.txt`.
- **Comentários em chinês no código Rust** e servidor unificado `aurora-server` (`PROTOCOL_VERSION = 7`).

---

## Documentação

| Arquivo | Descrição |
| --- | --- |
| [docs/USER_GUIDE.md](docs/USER_GUIDE.md) | Guia do usuário |
| [docs/PROTOCOL.md](docs/PROTOCOL.md) | Contrato do protocolo |
| [docs/SECURITY.md](docs/SECURITY.md) | Modelo de segurança |
| [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) | Arquitetura |
| [docs/ARCHITECTURE_V2.md](docs/ARCHITECTURE_V2.md) | Arquitetura V2 |
| [docs/DEPLOYMENT.md](docs/DEPLOYMENT.md) | Implantação e TLS |
| [docs/PACKAGING.md](docs/PACKAGING.md) | Empacotamento |
| [docs/PLATFORM.md](docs/PLATFORM.md) | Suporte de plataformas |
| [docs/ROADMAP.md](docs/ROADMAP.md) | Roteiro |
| [docs/TESTING.md](docs/TESTING.md) | Testes e verificação |
| [aurora-server/README.md](aurora-server/README.md) | Módulo servidor |
| [aurora-client/README.md](aurora-client/README.md) | Módulo cliente |

---

## Licença

Licença não comercial planejada: uso pessoal, aprendizado e pesquisa permitidos; uso comercial, hospedagem ou redistribuição requerem permissão escrita separada. Os metadados do Cargo ainda indicam `license = "MIT"` e não há arquivo `LICENSE`; deve ser alinhado antes do lançamento oficial.
