# Aurora Desk

<p align="center">🌐 <b>语言 / Language</b>：<a href="README.md">简体中文</a> · <a href="README.en.md">English</a> · <a href="README.zh-TW.md">繁體中文</a> · <a href="README.ja.md">日本語</a> · <a href="README.ko.md">한국어</a> · <a href="README.ru.md">Русский</a> · <a href="README.es.md">Español</a> · <a href="README.fr.md">Français</a> · <a href="README.de.md">Deutsch</a> · <a href="README.pt-BR.md">Português</a></p>

Aurora Desk est un logiciel de bureau à distance chiffré de bout en bout écrit en **Rust**. Il regroupe **Connexion**, **Partage (Hôte)**, **Paramètres** et **Aide** dans une seule application de bureau. La version `0.1.0` a validé une boucle locale réelle sous Windows : appairage par relais, capture d'écran, flux JPEG, affichage, injection clavier/souris et rejet des mots de passe erronés. Le serveur repose sur un binaire unique `aurora-server` (relais WebSocket + console `/admin` + client WASM `/app` + rendezvous/STUN UDP P2P intégré). Le flux écran privilégie le P2P avec bascule automatique vers le relais.

<p>
  <img alt="Release Build" src="https://github.com/shuying-code/aurora-desk/actions/workflows/release.yml/badge.svg">
  <img alt="Rust" src="https://img.shields.io/badge/rust-1.89%2B-orange">
  <img alt="Platform" src="https://img.shields.io/badge/platform-Windows%20%7C%20macOS%20%7C%20Linux%20%7C%20Android%20%7C%20Web%20PWA-2f6fed">
  <img alt="License" src="https://img.shields.io/badge/license-Non--Commercial%20(planned)%20%7C%20Cargo%3A%20MIT-yellow">
  <img alt="Release" src="https://img.shields.io/github/v/release/shuying-code/aurora-desk?display_name=tag">
</p>

> [!WARNING]
> Ce n'est pas une version de production. La validation sur machine réelle n'a été faite que sous Windows ; macOS et Linux ne sont pas encore vérifiés.

> [!NOTE]
> Le dépôt est structuré en **Cargo Workspace parallèle de 11 membres**, avec commentaires en chinois dans le code Rust et workflow unifié `.github/workflows/release.yml`. Voir [docs/ARCHITECTURE_V2.md](docs/ARCHITECTURE_V2.md), [aurora-server/README.md](aurora-server/README.md) et [aurora-client/README.md](aurora-client/README.md).

---

## Pourquoi Aurora Desk

- **Chiffrement E2E réel (relais zéro confiance)** : `Noise_XXpsk3_25519_ChaChaPoly_BLAKE2s` avec PSK dérivé par Argon2id ; `aurora-server` ne transmet que du texte chiffré.
- **Serveur mono-binaire + client web** : relais WS, rendezvous/STUN UDP P2P, `/admin` et `/app` (WASM) sans BDD ni CDN externes.
- **P2P prioritaire + repli automatique** : QUIC + Noise après hole punching UDP ; repli vers le relais après échec ou 5 s d'inactivité.
- **Workspace parallèle de 11 crates** : `aurora-proto` sans `tokio`/`quinn`, compatible WASM.
- **Mises à jour partielles faible latence** : capture continue WGC sous Windows, diffs par tuiles 64×64 (`FrameRect`), backpressure d'une image, panneau web local et zone de notification.

---

## Fonctionnalités

- **GUI 4 pages** : Connexion, Partage, Paramètres, Aide (documentation hors ligne incluse), style Aurora Glass (`Nebula / Mica / Solid`).
- **Capture & correctifs** : `xcap` (WGC sous Windows), `FrameChunk` / `FrameRect` 64×64 (image complète si >65 %), resync toutes les 300 images partielles.
- **Multi-clients** : 1 siège contrôleur + 3 spectateurs (handshakes Noise indépendants).
- **Double pile IPv4/IPv6 & reconnexion** : sondage parallèle, heartbeat 30 s, backoff exponentiel.
- **Voie vidéo rapide native** : marqueur 1 octet pour les images ordinaires entre clients natifs de même version (entrées, presse-papiers, fichiers et Winlogon toujours chiffrés Noise ; `AURORA_SECURE_VIDEO=1` force le chiffrement intégral).
- **Console `/admin` et client `/app`** : cookie `HttpOnly + SameSite=Strict` (30 min), client WASM Noise dans le navigateur (relais uniquement).
- **Panneau web local** : `http://127.0.0.1:17865/` (jeton à usage unique), `Ctrl+Alt+Shift+A` pour afficher/masquer ; fermer la fenêtre masque dans la barre.
- **Presse-papiers & fichiers** : texte (12 Kio) et PNG (4096×4096 / 4 Mio) ; fichiers bureau jusqu'à 4 Gio (blocs 60 Kio, `FileDigest` SHA-256, quota 16 Gio).
- **Enregistrement, verrouillage & barre** : `--record <DIR>` (MJPEG), blocage 5/10/20 échecs en 10 min → 1/5/30 min (`AURORA_HOST_LOCKOUT=off`), icône système et `--hidden`.
- **Non implémenté** : audio, presse-papiers fichiers, comptes/annuaire, backend d'approbation, TURN, validation NAT publique, signature/notarisation/auto-mise à jour.

---

## Pile technique et architecture

| Couche | Technologies |
| --- | --- |
| Async / réseau | `tokio 1`, `tokio-tungstenite 0.30`, `quinn 0.11.12` (QUIC + `rustls-ring`) |
| Serveur Web / WS | `axum 0.8` (`ws`), `subtle 2.6`, ressources / PWA intégrées |
| Crypto / protocole | `snow 0.10.2`, `argon2 0.5`, `sha2 0.10`, `zeroize 1.9`, `bincode 1.3` |
| GUI / rendu | `eframe 0.31.1` / `egui 0.31.1`, `wgpu 24.0` (DX12, repli `glow`) |
| Capture / entrée | `xcap 0.9.11`, `mozjpeg 0.10`, `zune-jpeg 0.4.14`, `fast_image_resize 6`, `enigo 0.6.1`, FFmpeg H.264 optionnel |
| Web / mobile / Docker | `aurora-web-core` (WASM), `aurora-android` (APK), `docker/Dockerfile` & `Dockerfile.release` |

```mermaid
flowchart LR
    C["Controller GUI / Android"] -->|"WebSocket"| R["aurora-server (relay + P2P)"]
    B["Browser /app (WASM)"] -->|"WebSocket Noise"| R
    H["Host (xcap + enigo)"] -->|"WebSocket"| R
    C <-->|"Noise_XXpsk3"| H
    C <==>|"QUIC over UDP + Noise"| H
```

11 membres : `crates/aurora-proto`, `crates/aurora-p2p`, `aurora-server/web-core`, `aurora-server`, `aurora-client-core`, `aurora-video`, `aurora-viewer`, `aurora-host`, `aurora-ui`, `aurora-client`, `aurora-android`.

### Pourquoi découper par Crate — parallélisme multi-crate avec Cargo Workspace

**Pourquoi le parallélisme multi-crate Cargo Workspace (le plus courant, meilleur ROI)**

L'unité de concurrence et de cache incrémental de Cargo est le **Crate** (et non chaque fichier `.rs`). Dans un seul Crate, le typage, le borrow-checker et l'expansion des proc-macros sont monothread et une seule modification invalide tout le Crate. Un DAG large et plat permet aux Crates en aval de compiler en parallèle dès l'émission du `.rmeta` amont (sans attendre le codegen LLVM). Combiné à `default-members`, `[target.'cfg(...)'.dependencies]` et aux profils étagés (`[profile.dev]` `debug = "line-tables-only"` + deps `opt-level = 2`, `[profile.release-fast]`, `[profile.release]` `thin LTO` / `lto = "thin"`), les temps de compilation restent très courts.

**Pourquoi `aurora-desk` est découpé en ces 11 Crates exacts**

L'ancien monolithe `aurora-client` de 1.25 MB (`app_controller.rs` : 299 KB / 7,017 lignes) mélangeait 5 piles lourdes avec un double linkage `bin`/`cdylib`, et `aurora-common` liait le protocole pur à `quinn`/`tokio`. Avec `default-members = ["aurora-server", "aurora-client"]` :

```mermaid
flowchart BT
    subgraph L0["L0: Base sans tokio / GUI (1-2s .rmeta)"]
        PROTO["aurora-proto<br/>compatible WASM"]
        CC["aurora-client-core<br/>Settings / UiSnapshot / UiCommand"]
    end

    subgraph L1["L1: Couche parallèle multicœur à 5 voies"]
        P2P["aurora-p2p<br/>quinn / STUN"]
        WEB["aurora-web-core<br/>WASM cdylib"]
        VID["aurora-video<br/>wgpu / mozjpeg"]
        HOST["aurora-host<br/>xcap / enigo / Win32"]
        UI["aurora-ui<br/>383 KB pur egui"]
    end

    subgraph L2["L2: Lib viewer partagée et 3 cibles"]
        SRV["aurora-server<br/>bin · default-members"]
        VWR["aurora-viewer<br/>bureau + Android partagé"]
        CLI["aurora-client<br/>bin + UAC build.rs · sans cdylib · default-members"]
        AND["aurora-android<br/>cdylib: aurora_client_lib · omet Host/Axum/notif"]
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

| Couche / Crate | Dépendances lourdes isolées / frontière | Bénéfice direct |
| --- | --- | --- |
| `crates/aurora-proto` | Zéro `tokio`/`quinn`, compatible WASM | `.rmeta` en 1–2s ; partagé par serveur, bureau et `aurora-web-core` |
| `crates/aurora-p2p` | `quinn`, rendezvous, STUN/NAT punch, transport dual-stack | Isole QUIC du protocole et de WASM |
| `aurora-server/web-core` | `cdylib` WASM navigateur, réutilise `crates/aurora-proto` | Compilation web légère et découplée |
| `aurora-server` | Relais WS + P2P intégré + `/admin` + `/app` serveur `bin` | Aucune dépendance GUI, capture ou vidéo |
| `crates/aurora-client-core` | Config, `Settings`, DTO, contrats `UiSnapshot`/`UiCommand` | Casse le cycle `model <-> video/clipboard` pour compiler `aurora-p2p`, `aurora-video`, `aurora-host` et `aurora-ui` en parallèle à 5 voies |
| `crates/aurora-video` | `wgpu 24` / `mozjpeg` / `fast_image_resize` / D3D11 / FFmpeg H.264 | Les éditions UI/réseau évitent GPU et codecs |
| `crates/aurora-viewer` | `ControllerSession`, fichiers, presse-papiers, curseur | Partagé entre bureau et Android |
| `crates/aurora-host` | Bureau uniquement : `xcap`, `enigo`, bureau sécurisé Win32, `HostSession`, enregistrement | Exclu d'Android et WASM |
| `crates/aurora-ui` | 383 KB d'UI pure `egui` | Itération UI très rapide sans dépendances lourdes |
| `aurora-client` | `bin` bureau pur (`aurora-client` & `aurora-smoke`), CLI, zone de notif, Axum local, `build.rs` UAC Windows, sans `cdylib` | Supprime le double linkage `bin`/`cdylib` |
| `crates/aurora-android` | `cdylib` Android pur (`aurora_client_lib`), sans `aurora-host`/`axum`/notif | Builds NDK légers sans code bureau |

**Gains incrémentaux et multi-cibles**

- Modifier `crates/aurora-ui` (383 KB pur `egui`) ne recompile que `aurora-ui` et le linkage fin, en ignorant `wgpu`/`mozjpeg`/`xcap`/`quinn`.
- Modifier `crates/aurora-proto` émet `.rmeta` en ~1–2s et débloque immédiatement les Crates aval en parallèle sans attendre LLVM codegen.
- `default-members = ["aurora-server", "aurora-client"]` évite WASM et Android lors des builds bureau ; `aurora-client` retire `cdylib` et `aurora-android` omet `aurora-host`/`axum`/notif.
- Profils `[profile.dev]` (`debug = "line-tables-only"`, deps `opt-level = 2`), `[profile.release-fast]` et `[profile.release]` (`thin LTO` / `lto = "thin"`) allient réactivité et binaires optimisés.

---

## Console, client navigateur et panneau local

- `/admin` (et `/`) : sondage toutes les 3 s, codes de session, IP, durée, stats P2P et accès à `/app`.
- `/app` : client WASM même origine (Edge/Firefox testés sous Windows ; Safari non testé).
- `http://127.0.0.1:17865/` : panneau local en loopback uniquement.

Identifiants admin (`AURORA_ADMIN_USERNAME` / `AURORA_ADMIN_PASSWORD`) distincts du mot de passe hôte. Reconstruction WASM : `scripts/build-web-core.ps1`.

---

## Plateformes prises en charge

| Plateforme | Capture | Entrée | Statut |
| --- | --- | --- | --- |
| Windows 10/11 (x64 / ARM64 exp.) | `xcap` (WGC) | `enigo` | ✅ Validé sur matériel réel |
| macOS (Universal) | Capture d'écran | Accessibilité | ⚠️ Build CI, non vérifié |
| Linux X11 (x64/arm64/armv7/musl) | Chemin présent | Chemin présent | ⚠️ Build CI, non vérifié |
| Linux Wayland | Portal requis | Limité | ❌ Non implémenté |
| Android (arm64-v8a / armeabi-v7a) | — (contrôle) | Tactile | ⚠️ APK CI (`aurora-android`) |
| Web PWA (`/app`) | — (contrôle) | Souris/clavier | ✅ Edge / Firefox (Windows) |

Sous Windows, l'élévation UAC unique installe `aurora-secure-service.exe` dans `%ProgramFiles%\Aurora Desk` (`--uninstall` pour désinstaller) afin de gérer l'écran de verrouillage/UAC. Voir [docs/PLATFORM.md](docs/PLATFORM.md).

---

## Compilation

Nécessite Rust **1.89+** (`edition = "2021"`). Membres par défaut : `aurora-server`, `aurora-client`.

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

## Artefacts précompilés / multiplateformes

- **Releases** : <https://github.com/shuying-code/aurora-desk/releases>
- **Workflow unifié** : [`.github/workflows/release.yml`](.github/workflows/release.yml) (`Release Build`) — Windows, macOS Universal, Linux (x64/musl/arm64/armv7), Android APK, Web PWA, image Docker multi-arch GHCR et `SHA256SUMS.txt`.

```bash
docker pull ghcr.io/shuying-code/aurora-desk/aurora-server:latest
docker run --rm -p 8765:8765 -p 8765:8765/udp \
  -e AURORA_ADMIN_PASSWORD='<mot-de-passe-admin-fort>' \
  ghcr.io/shuying-code/aurora-desk/aurora-server:latest
# Depuis les sources : docker build -t aurora-server -f docker/Dockerfile .
```

---

## Utilisation

```powershell
$env:AURORA_BIND = '127.0.0.1:18765'; $env:AURORA_P2P_BIND = '127.0.0.1:18766'
$env:AURORA_ADMIN_PASSWORD = '<mot-de-passe-admin-fort>'
cargo run -p aurora-server --offline

aurora-server probe --server 127.0.0.1:18766 --code 123456789 --role host --timeout 10
'<mot-de-passe-appairage>' | cargo run -p aurora-client --offline -- host --relay ws://127.0.0.1:18765 --password-stdin --fps 30
cargo run -p aurora-client --offline
```

Journaux Windows : `%APPDATA%\AuroraDesk\logs\aurora-client.log`. Voir [docs/USER_GUIDE.md](docs/USER_GUIDE.md).

---

## Configuration

| Variable | Description |
| --- | --- |
| `AURORA_BIND` / `AURORA_MAX_ROOMS` | Adresse HTTP/WS (`0.0.0.0:8765`) et max salles (`4096`) |
| `AURORA_TRUST_PROXY` / `AURORA_ALLOWED_ORIGINS` | En-têtes proxy fiables et liste Origin WS |
| `AURORA_ADMIN_USERNAME` / `AURORA_ADMIN_PASSWORD` / `AURORA_ADMIN_CONFIG` | Identifiants admin et chemin persistant |
| `AURORA_P2P_ENABLED` / `AURORA_P2P_BIND` / `AURORA_P2P_MAX_ROOMS` / `AURORA_P2P_ROOM_TTL_SECS` | P2P UDP intégré (`0.0.0.0:8765`) |
| `AURORA_RENDERER` / `AURORA_VSYNC` | `wgpu`/`glow` et VSync |
| `AURORA_SECURE_VIDEO` / `AURORA_HOST_LOCKOUT` / `AURORA_AUTO_P2P` | Chiffrement total, blocage, auto-P2P |
| `AURORA_FFMPEG` / `AURORA_H264_GOP` / `AURORA_H264_MAX_BITRATE` | Chemin FFmpeg et réglage H.264 |
| `AURORA_START_PAGE` / `AURORA_MASK_SECRETS` / `RUST_LOG` | Page initiale, masquage et logs |

---

## Répertoires de données

| Plateforme | Chemins |
| --- | --- |
| Windows | `%APPDATA%\AuroraDesk\logs\aurora-client.log`, service `%ProgramFiles%\Aurora Desk` |
| macOS | `~/Library/Application Support`, LaunchAgent |
| Linux | `$XDG_CONFIG_HOME` / `$XDG_STATE_HOME`, XDG `.desktop` |
| Fichiers | `--receive-dir` / `--share-dir`, `.aurora-part-*`, quota 16 Gio, réserve 512 Mio |

---

## Aperçu de l'API

| Méthode | Route | Auth | Rôle |
| --- | --- | --- | --- |
| `GET` | `/`, `/admin`, `/app` | Public | Console admin / client WASM |
| `GET` | `/health`, `/api/info`, `/api/status` | Public | Santé, version (`PROTOCOL_VERSION = 7`) et métriques |
| `GET` / `POST` | `/api/admin/session`, `/api/admin/login`, `/api/admin/logout`, `/api/admin/change-password` | Par route | Session admin (HttpOnly Cookie) |
| `GET` | `/api/admin/overview` | Cookie admin | Salles, codes, IP et stats P2P |
| `GET` | `/ws` | Appairage + Noise | Signalisation et flux chiffré |
| `GET` | `/assets/{name}`, `/assets/icons/{name}`, `/manifest.webmanifest`, `/sw.js`, `/favicon.ico` | Public | Ressources statiques et PWA |

Panneau local (`127.0.0.1`) : `GET /`, `/assets/app.css`, `/assets/app.js`, `/api/snapshot`, `/api/frame`, `POST /api/command`. P2P UDP sur `8765/udp`.

---

## Structure du projet

```text
aurora-desk/
├─ Cargo.toml                     # Workspace de 11 membres
├─ README.md                      # + 9 traductions
├─ start-server.bat
├─ crates/                        # aurora-proto / p2p / client-core / video / viewer / host / ui / android
├─ aurora-server/                 # Serveur + assets/ + web-core/ + README.md
├─ aurora-client/                 # Bureau + aurora-smoke + README.md
├─ docker/                        # Dockerfile / Dockerfile.release
├─ scripts/                       # Scripts de build
├─ docs/                          # Documentation
└─ .github/workflows/release.yml  # Workflow Release Build unifié
```

---

## Vérification

- `2026-12-09` (Windows 11 `10.0.26200`, Rust `1.97.1`) : `cargo check`, `cargo test` (206 réussites), `cargo fmt --check`, `cargo build --release` réussis.
- Loopback Windows vérifié : capture (`1280×720` / `1600×900`), correctifs, saisie, reconnexion, P2P (historique), Edge/Firefox `/admin` et `/app`, fichiers et panneau local.
- Sécurité : le relais ne déchiffre pas `payload`, mais sert le WASM `/app` ; utilisez toujours `wss://` et `AURORA_TRUST_PROXY=1`. Voir [docs/SECURITY.md](docs/SECURITY.md).

---

## FAQ

- **Faut-il un serveur P2P séparé ?** Non, il est intégré dans `aurora-server` sur `8765/udp` (`AURORA_P2P_ENABLED=0` pour désactiver).
- **Pourquoi fermer la fenêtre laisse l'application tourner ?** Elle se masque dans la barre (`Ctrl+Alt+Shift+A` pour rappeler) ; utilisez « Quitter complètement ».
- **Conseils d'exposition publique ?** Reverse proxy TLS (`wss://`), `AURORA_BIND=127.0.0.1:8765`, `AURORA_TRUST_PROXY=1` et `AURORA_ADMIN_PASSWORD` fort.

---

## Retours et bugs (Issues)

<https://github.com/shuying-code/aurora-desk/issues/new/choose> (**ne partagez jamais de mots de passe, PSK, codes ou clés**). Sécurité : [docs/SECURITY.md](docs/SECURITY.md).

---

## Résumé des mises à jour

- **Cargo Workspace parallèle de 11 crates**.
- **Workflow unifié** [`.github/workflows/release.yml`](.github/workflows/release.yml) (`Release Build`) avec tags `vXX.XX.XX`, GHCR et `SHA256SUMS.txt`.
- **Commentaires chinois dans le code Rust** et serveur unifié `aurora-server` (`PROTOCOL_VERSION = 7`).

---

## Documentation

| Fichier | Description |
| --- | --- |
| [docs/USER_GUIDE.md](docs/USER_GUIDE.md) | Guide utilisateur |
| [docs/PROTOCOL.md](docs/PROTOCOL.md) | Contrat de protocole |
| [docs/SECURITY.md](docs/SECURITY.md) | Modèle de sécurité |
| [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) | Architecture |
| [docs/ARCHITECTURE_V2.md](docs/ARCHITECTURE_V2.md) | Architecture V2 |
| [docs/DEPLOYMENT.md](docs/DEPLOYMENT.md) | Déploiement et TLS |
| [docs/PACKAGING.md](docs/PACKAGING.md) | Empaquetage |
| [docs/PLATFORM.md](docs/PLATFORM.md) | Support plateformes |
| [docs/ROADMAP.md](docs/ROADMAP.md) | Feuille de route |
| [docs/TESTING.md](docs/TESTING.md) | Tests et validation |
| [aurora-server/README.md](aurora-server/README.md) | Module serveur |
| [aurora-client/README.md](aurora-client/README.md) | Module client |

---

## Licence

Licence non commerciale prévue : usage personnel, apprentissage et recherche autorisés ; tout usage commercial, hébergement ou redistribution nécessite une autorisation écrite distincte. Cargo indique encore `license = "MIT"` et aucun fichier `LICENSE` n'est présent ; à aligner avant publication officielle.
