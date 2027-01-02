# Aurora Desk

<p align="center">🌐 <b>语言 / Language</b>：<a href="README.md">简体中文</a> · <a href="README.en.md">English</a> · <a href="README.zh-TW.md">繁體中文</a> · <a href="README.ja.md">日本語</a> · <a href="README.ko.md">한국어</a> · <a href="README.ru.md">Русский</a> · <a href="README.es.md">Español</a> · <a href="README.fr.md">Français</a> · <a href="README.de.md">Deutsch</a> · <a href="README.pt-BR.md">Português</a></p>

Aurora Desk — проект удалённого рабочего стола со сквозным шифрованием на **Rust**. Целевая форма — единое настольное приложение с разделами «Подключение», «Разрешить доступ», «Настройки» и «Справка». Версия `0.1.0` прошла локальную loopback-проверку на Windows: сопряжение через relay, захват экрана, передача JPEG-кадров, отображение, инъекция ввода и отклонение неверного пароля. Сервер реализован как единый бинарник `aurora-server` (WebSocket relay + веб-консоль `/admin` + встроенный WASM-клиент `/app` + встроенный UDP P2P rendezvous/STUN). Данные экрана сначала пытаются идти напрямую по P2P и автоматически откатываются на relay при сбое.

<p>
  <img alt="Release Build" src="https://github.com/shuying-code/aurora-desk/actions/workflows/release.yml/badge.svg">
  <img alt="Rust" src="https://img.shields.io/badge/rust-1.89%2B-orange">
  <img alt="Platform" src="https://img.shields.io/badge/platform-Windows%20%7C%20macOS%20%7C%20Linux%20%7C%20Android%20%7C%20Web%20PWA-2f6fed">
  <img alt="License" src="https://img.shields.io/badge/license-Non--Commercial%20(planned)%20%7C%20Cargo%3A%20MIT-yellow">
  <img alt="Release" src="https://img.shields.io/github/v/release/shuying-code/aurora-desk?display_name=tag">
</p>

> [!WARNING]
> Это не production-релиз. Реальная проверка на железе выполнена только на Windows; пути macOS и Linux пока не проверены.

> [!NOTE]
> Репозиторий организован как **11-crate параллельный Cargo Workspace** с единым workflow `.github/workflows/release.yml` и китайскими комментариями в исходном коде Rust. Подробнее: [docs/ARCHITECTURE_V2.md](docs/ARCHITECTURE_V2.md), [aurora-server/README.md](aurora-server/README.md), [aurora-client/README.md](aurora-client/README.md).

---

## Почему Aurora Desk

- **Сквозное шифрование (zero-trust relay)**: `Noise_XXpsk3_25519_ChaChaPoly_BLAKE2s` с PSK, вычисляемым через Argon2id из пароля и кода сессии. `aurora-server` пересылает только шифротекст.
- **Один бинарник сервера + веб-клиент**: WS relay, UDP P2P rendezvous/STUN, `/admin` и `/app` (WASM) без внешней БД и CDN.
- **Приоритет P2P + автооткат**: после UDP hole punching видео идёт по QUIC + Noise; при сбое или 5 с простоя — автооткат на relay.
- **11-Crate Workspace**: `aurora-proto` не зависит от `tokio`/`quinn` и совместим с WASM; чёткие границы между сервером, десктопом и Android.
- **Частичные обновления с низкой задержкой**: постоянный WGC-захват на Windows, 64×64 тайловые диффы (`FrameRect`), backpressure на 1 кадр, локальная веб-панель и трей.

---

## Возможности

- **4 страницы GUI**: подключение, доступ, настройки, справка (встроенные офлайн-документы), тема Aurora Glass (`Nebula / Mica / Solid`).
- **Захват и тайловые диффы**: `xcap` (Windows WGC), JPEG-чанки `FrameChunk` / `FrameRect` (откат на полный кадр при >65% изменений), полная пересинхронизация каждые 300 частичных кадров.
- **Несколько клиентов**: до 1 места управления + 3 места просмотра (независимые Noise-сессии).
- **IPv4/IPv6 и переподключение**: параллельный замер задержки, heartbeat 30 с, экспоненциальный backoff.
- **Быстрый видеоканал**: между нативными клиентами одной версии обычные кадры могут идти с 1-байтовым маркером открытого видео; ввод, буфер, файлы и Winlogon всегда шифруются Noise (`AURORA_SECURE_VIDEO=1` запрещает открытый путь).
- **Консоль `/admin` и браузер `/app`**: cookie `HttpOnly + SameSite=Strict` (30 мин), WASM Noise в браузере (только relay).
- **Локальная веб-панель**: `http://127.0.0.1:17865/` (одноразовый токен), `Ctrl+Alt+Shift+A` скрытие/показ, закрытие окна прячет в трей.
- **Буфер обмена и файлы**: текст (12 КиБ) / PNG (4096×4096, 4 МиБ); передача файлов на десктопе до 4 ГиБ (60 КиБ чанки, `FileDigest` SHA-256, квота 16 ГиБ).
- **Запись, блокировка и трей**: `--record <DIR>` (MJPEG), блокировка 5/10/20 ошибок за 10 мин → 1/5/30 мин (`AURORA_HOST_LOCKOUT=off`), трей и `--hidden`.
- **Не реализовано**: аудио, файловый буфер обмена, аккаунты/каталог устройств, бэкенд одобрений, TURN, проверка через реальный NAT, подпись/нотаризация/автообновление.

---

## Стек технологий и архитектура

| Слой | Технологии |
| --- | --- |
| Async / сеть | `tokio 1`, `tokio-tungstenite 0.30`, `quinn 0.11.12` (QUIC + `rustls-ring`) |
| Сервер Web / WS | `axum 0.8` (`ws`), `subtle 2.6`, встроенные ассеты / PWA |
| Криптография / протокол | `snow 0.10.2`, `argon2 0.5`, `sha2 0.10`, `zeroize 1.9`, `bincode 1.3` |
| GUI / рендер | `eframe 0.31.1` / `egui 0.31.1`, `wgpu 24.0` (DX12, откат на `glow`) |
| Захват / ввод | `xcap 0.9.11`, `mozjpeg 0.10`, `zune-jpeg 0.4.14`, `fast_image_resize 6`, `enigo 0.6.1`, опц. FFmpeg H.264 |
| Web / Mobile / Docker | `aurora-web-core` (WASM), `aurora-android` (APK), `docker/Dockerfile` & `Dockerfile.release` |

```mermaid
flowchart LR
    C["Controller GUI / Android"] -->|"WebSocket"| R["aurora-server (relay + P2P)"]
    B["Browser /app (WASM)"] -->|"WebSocket Noise"| R
    H["Host (xcap + enigo)"] -->|"WebSocket"| R
    C <-->|"Noise_XXpsk3"| H
    C <==>|"QUIC over UDP + Noise"| H
```

11 модулей: `crates/aurora-proto`, `crates/aurora-p2p`, `aurora-server/web-core`, `aurora-server`, `crates/aurora-client-core`, `crates/aurora-video`, `crates/aurora-viewer`, `crates/aurora-host`, `crates/aurora-ui`, `aurora-client`, `aurora-android`.

### Зачем делить на Crate — параллельная сборка Cargo Workspace

**Почему мульти-Crate параллелизм Cargo Workspace (самый частый и выгодный подход)**

Единица параллелизма и инкрементального кэша Cargo — **Crate**, а не отдельный файл `.rs`. Внутри одного Crate проверка типов, borrow-checker и раскрытие proc-macro выполняются в один поток, а любая правка инвалидирует весь Crate. Широкий плоский DAG позволяет зависимым Crate компилироваться параллельно сразу после генерации `.rmeta` (не дожидаясь LLVM codegen). В сочетании с `default-members`, `[target.'cfg(...)'.dependencies]` и профилями (`[profile.dev]` с `debug = "line-tables-only"` и `opt-level = 2` для зависимостей, `[profile.release-fast]`, `[profile.release]` с `thin LTO` / `lto = "thin"`) это резко ускоряет сборку.

**Почему в `aurora-desk` именно эти 11 Crate**

Ранее монолит `aurora-client` на 1.25 MB (`app_controller.rs`: 299 KB / 7,017 строк) смешивал 5 тяжёлых стеков и двойную линковку `bin`/`cdylib`, а старый `aurora-common` привязывал протокол к `quinn`/`tokio`. Разделение на 11 Crate (`default-members = ["aurora-server", "aurora-client"]`):

```mermaid
flowchart BT
    subgraph L0["L0: База без tokio / GUI (1-2s .rmeta)"]
        PROTO["aurora-proto<br/>совместим с WASM"]
        CC["aurora-client-core<br/>Settings / UiSnapshot / UiCommand"]
    end

    subgraph L1["L1: 5-поточный параллельный слой"]
        P2P["aurora-p2p<br/>quinn / STUN"]
        WEB["aurora-web-core<br/>WASM cdylib"]
        VID["aurora-video<br/>wgpu / mozjpeg"]
        HOST["aurora-host<br/>xcap / enigo / Win32"]
        UI["aurora-ui<br/>383 KB чистый egui"]
    end

    subgraph L2["L2: Общая библиотека viewer и 3 цели сборки"]
        SRV["aurora-server<br/>bin · default-members"]
        VWR["aurora-viewer<br/>общий для десктопа и Android"]
        CLI["aurora-client<br/>bin + UAC build.rs · без cdylib · default-members"]
        AND["aurora-android<br/>cdylib: aurora_client_lib · без Host/Axum/трея"]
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

| Слой / Crate | Изолированные зависимости / граница | Прямой выигрыш |
| --- | --- | --- |
| `crates/aurora-proto` | Без `tokio`/`quinn`, совместим с WASM | `.rmeta` за 1–2s; общий для сервера, десктопа и `aurora-web-core` |
| `crates/aurora-p2p` | `quinn`, rendezvous, STUN/NAT-пробив, двухстековый транспорт | Изолирует QUIC от протокола и WASM |
| `aurora-server/web-core` | Браузерный WASM `cdylib`, переиспользует `crates/aurora-proto` | Минимальная сборка без десктопных и серверных стеков |
| `aurora-server` | WS-релей + встроенный P2P + `/admin` + `/app` серверный `bin` | Не тянет GUI, захват и видеокодеки |
| `crates/aurora-client-core` | Конфиг, `Settings`, DTO, контракты `UiSnapshot`/`UiCommand` | Разрывает цикл `model <-> video/clipboard` — `aurora-p2p`, `aurora-video`, `aurora-host`, `aurora-ui` собираются в 5 потоков |
| `crates/aurora-video` | `wgpu 24` / `mozjpeg` / `fast_image_resize` / D3D11 / FFmpeg H.264 | Правки UI и сети пропускают тяжёлую графику и кодеки |
| `crates/aurora-viewer` | `ControllerSession`, файлы, буфер обмена, курсор | Общий для десктопа и Android |
| `crates/aurora-host` | Только десктоп: `xcap`, `enigo`, Win32 secure desktop, `HostSession`, запись | Исключён из Android и WASM |
| `crates/aurora-ui` | 383 KB чистой библиотеки `egui` | Быстрая пересборка UI без тяжёлых зависимостей |
| `aurora-client` | Десктопный чистый `bin` (`aurora-client` и `aurora-smoke`), CLI, трей, локальный Axum, Windows UAC `build.rs`, без `cdylib` | Убрана двойная линковка `bin`/`cdylib` |
| `crates/aurora-android` | Android чистый `cdylib` (`aurora_client_lib`), без `aurora-host`/`axum`/трея | Компактная NDK-сборка без десктопного кода |

**Выигрыши инкрементальной и кросс-целевой сборки**

- Правки `crates/aurora-ui` (383 KB чистый `egui`) пересобирают только `aurora-ui` и тонкую линковку, минуя `wgpu`/`mozjpeg`/`xcap`/`quinn`.
- Изменения в `crates/aurora-proto` дают `.rmeta` за 1–2s и сразу запускают параллельную сборку зависимых Crate без ожидания LLVM codegen.
- `default-members = ["aurora-server", "aurora-client"]` пропускает WASM и Android при обычной десктопной сборке; `aurora-client` без `cdylib`, `aurora-android` без `aurora-host`/`axum`/трея.
- Профили `[profile.dev]` (`debug = "line-tables-only"`, `opt-level = 2` для зависимостей), `[profile.release-fast]` и `[profile.release]` (`thin LTO` / `lto = "thin"`) балансируют скорость разработки и релизное качество.

---

## Консоль, браузерный клиент и локальная панель

- `/admin` (и `/`): опрос каждые 3 с, коды сессий, IP, длительность, статистика P2P, переход в `/app`.
- `/app`: WASM-клиент того же источника (проверено в Edge/Firefox на Windows; Safari не проверен).
- `http://127.0.0.1:17865/`: локальная панель только на loopback.

Учётные данные администратора задаются через `AURORA_ADMIN_USERNAME` / `AURORA_ADMIN_PASSWORD` отдельно от пароля хоста. Пересборка WASM: `scripts/build-web-core.ps1`.

---

## Поддерживаемые платформы

| Платформа | Захват | Ввод | Статус |
| --- | --- | --- | --- |
| Windows 10/11 (x64 / ARM64 эксп.) | `xcap` (WGC) | `enigo` | ✅ Проверено на реальном железе |
| macOS (Universal) | Screen Recording | Accessibility | ⚠️ Сборка CI, не проверено |
| Linux X11 (x64/arm64/armv7/musl) | Есть код | Есть код | ⚠️ Сборка CI, не проверено |
| Linux Wayland | Нужен portal | Ограничено | ❌ Не реализовано |
| Android (arm64-v8a / armeabi-v7a) | — (клиент) | Тач | ⚠️ APK в CI (`aurora-android`) |
| Web PWA (`/app`) | — (клиент) | Мышь/клавиатура | ✅ Edge / Firefox (Windows) |

На Windows однократный UAC при старте устанавливает `aurora-secure-service.exe` в `%ProgramFiles%\Aurora Desk` (удаление: `--uninstall`) для работы с экраном блокировки/UAC. См. [docs/PLATFORM.md](docs/PLATFORM.md).

---

## Сборка

Требуется Rust **1.89+** (`edition = "2021"`). Члены по умолчанию: `aurora-server`, `aurora-client`.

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

## Готовые сборки / Кроссплатформенные артефакты

- **Releases**: <https://github.com/shuying-code/aurora-desk/releases>
- **Единый workflow**: [`.github/workflows/release.yml`](.github/workflows/release.yml) (`Release Build`) — Windows, macOS Universal, Linux (x64/musl/arm64/armv7), Android APK, Web PWA, мультиархитектурный Docker-образ GHCR и `SHA256SUMS.txt`.

```bash
docker pull ghcr.io/shuying-code/aurora-desk/aurora-server:latest
docker run --rm -p 8765:8765 -p 8765:8765/udp \
  -e AURORA_ADMIN_PASSWORD='<strong-admin-password>' \
  ghcr.io/shuying-code/aurora-desk/aurora-server:latest
# Из исходников: docker build -t aurora-server -f docker/Dockerfile .
```

---

## Использование

```powershell
$env:AURORA_BIND = '127.0.0.1:18765'; $env:AURORA_P2P_BIND = '127.0.0.1:18766'
$env:AURORA_ADMIN_PASSWORD = '<strong-admin-password>'
cargo run -p aurora-server --offline

aurora-server probe --server 127.0.0.1:18766 --code 123456789 --role host --timeout 10
'<pairing-password>' | cargo run -p aurora-client --offline -- host --relay ws://127.0.0.1:18765 --password-stdin --fps 30
cargo run -p aurora-client --offline
```

Логи на Windows: `%APPDATA%\AuroraDesk\logs\aurora-client.log`. Подробнее: [docs/USER_GUIDE.md](docs/USER_GUIDE.md).

---

## Конфигурация

| Переменная | Описание |
| --- | --- |
| `AURORA_BIND` / `AURORA_MAX_ROOMS` | Адрес HTTP/WS (`0.0.0.0:8765`) и макс. комнат (`4096`) |
| `AURORA_TRUST_PROXY` / `AURORA_ALLOWED_ORIGINS` | Доверие к заголовкам прокси и список Origin для WS |
| `AURORA_ADMIN_USERNAME` / `AURORA_ADMIN_PASSWORD` / `AURORA_ADMIN_CONFIG` | Учётные данные и файл конфигурации администратора |
| `AURORA_P2P_ENABLED` / `AURORA_P2P_BIND` / `AURORA_P2P_MAX_ROOMS` / `AURORA_P2P_ROOM_TTL_SECS` | Встроенный UDP P2P (`0.0.0.0:8765`) |
| `AURORA_RENDERER` / `AURORA_VSYNC` | `wgpu`/`glow` и вертикальная синхронизация |
| `AURORA_SECURE_VIDEO` / `AURORA_HOST_LOCKOUT` / `AURORA_AUTO_P2P` | Полное шифрование видео, блокировка, авто-P2P |
| `AURORA_FFMPEG` / `AURORA_H264_GOP` / `AURORA_H264_MAX_BITRATE` | Путь FFmpeg и параметры H.264 |
| `AURORA_START_PAGE` / `AURORA_MASK_SECRETS` / `RUST_LOG` | Стартовая страница, маскировка паролей, логи |

---

## Рабочие и служебные каталоги

| Платформа | Пути |
| --- | --- |
| Windows | `%APPDATA%\AuroraDesk\logs\aurora-client.log`, служба `%ProgramFiles%\Aurora Desk` |
| macOS | `~/Library/Application Support`, LaunchAgent |
| Linux | `$XDG_CONFIG_HOME` / `$XDG_STATE_HOME`, XDG `.desktop` |
| Файлы | `--receive-dir` / `--share-dir`, `.aurora-part-*`, квота 16 ГиБ, резерв 512 МиБ |

---

## Обзор API

| Метод | Путь | Авторизация | Назначение |
| --- | --- | --- | --- |
| `GET` | `/`, `/admin`, `/app` | Публичный | Консоль администратора / WASM-клиент |
| `GET` | `/health`, `/api/info`, `/api/status` | Публичный | Здоровье, версия протокола (`PROTOCOL_VERSION = 7`), агрегаты |
| `GET` / `POST` | `/api/admin/session`, `/api/admin/login`, `/api/admin/logout`, `/api/admin/change-password` | По маршруту | Сессия администратора (HttpOnly Cookie) |
| `GET` | `/api/admin/overview` | Cookie | Комнаты, коды, IP, статистика P2P |
| `GET` | `/ws` | Пара + Noise | Сигналинг и передача кадров |
| `GET` | `/assets/{name}`, `/assets/icons/{name}`, `/manifest.webmanifest`, `/sw.js`, `/favicon.ico` | Публичный | Статика и PWA |

Локальная панель (`127.0.0.1`): `GET /`, `/assets/app.css`, `/assets/app.js`, `/api/snapshot`, `/api/frame`, `POST /api/command`. UDP P2P: `8765/udp`.

---

## Структура проекта

```text
aurora-desk/
├─ Cargo.toml                     # Workspace из 11 членов
├─ README.md                      # + 9 переводов README
├─ start-server.bat
├─ crates/                        # aurora-proto / p2p / client-core / video / viewer / host / ui / android
├─ aurora-server/                 # Сервер + assets/ + web-core/ + README.md
├─ aurora-client/                 # Десктоп + aurora-smoke + README.md
├─ docker/                        # Dockerfile / Dockerfile.release
├─ scripts/                       # Скрипты сборки
├─ docs/                          # Документация
└─ .github/workflows/release.yml  # Единый Release Build workflow
```

---

## Проверка

- `2026-12-09` (Windows 11 `10.0.26200`, Rust `1.97.1`): `cargo check`, `cargo test` (206 тестов), `cargo fmt --check`, `cargo build --release` пройдены.
- Loopback Windows подтвердил захват (`1280×720` / `1600×900`), частичные патчи, ввод, переподключение, P2P (исторический прогон отдельного сервера), Edge/Firefox `/admin` & `/app`, передачу файлов и локальную панель.
- Безопасность: relay не видит содержимое `payload`, но раздаёт WASM `/app` с того же источника. В интернете используйте `wss://` и `AURORA_TRUST_PROXY=1`. См. [docs/SECURITY.md](docs/SECURITY.md).

---

## FAQ

- **Нужен ли отдельный P2P-сервер?** Нет, встроен в `aurora-server` на `8765/udp` (`AURORA_P2P_ENABLED=0` отключает).
- **Почему закрытие окна не завершает процесс?** Приложение прячется в трей; выход — через «Полный выход» или `Ctrl+Alt+Shift+A` для возврата окна.
- **Что важно при публикации в интернет?** Reverse proxy с TLS (`wss://`), `AURORA_BIND=127.0.0.1:8765`, `AURORA_TRUST_PROXY=1` и стойкий `AURORA_ADMIN_PASSWORD`.

---

## Обратная связь (Issues)

<https://github.com/shuying-code/aurora-desk/issues/new/choose> (**никогда не прикладывайте пароли, PSK, коды сессий или ключи**). По уязвимостям см. [docs/SECURITY.md](docs/SECURITY.md).

---

## Сводка обновлений

- **11-crate параллельный Cargo Workspace**.
- **Единый workflow** [`.github/workflows/release.yml`](.github/workflows/release.yml) (`Release Build`) с автоинкрементом `vXX.XX.XX`, GHCR и `SHA256SUMS.txt`.
- **Полные китайские комментарии** в Rust-коде и единый процесс `aurora-server` (`PROTOCOL_VERSION = 7`).

---

## Документация

| Файл | Описание |
| --- | --- |
| [docs/USER_GUIDE.md](docs/USER_GUIDE.md) | Руководство пользователя |
| [docs/PROTOCOL.md](docs/PROTOCOL.md) | Контракт протокола |
| [docs/SECURITY.md](docs/SECURITY.md) | Модель безопасности |
| [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) | Архитектура |
| [docs/ARCHITECTURE_V2.md](docs/ARCHITECTURE_V2.md) | Архитектура V2 |
| [docs/DEPLOYMENT.md](docs/DEPLOYMENT.md) | Развёртывание и TLS |
| [docs/PACKAGING.md](docs/PACKAGING.md) | Сборка пакетов |
| [docs/PLATFORM.md](docs/PLATFORM.md) | Поддержка платформ |
| [docs/ROADMAP.md](docs/ROADMAP.md) | Дорожная карта |
| [docs/TESTING.md](docs/TESTING.md) | Тестирование |
| [aurora-server/README.md](aurora-server/README.md) | Модуль сервера |
| [aurora-client/README.md](aurora-client/README.md) | Модуль клиента |

---

## Лицензия

Планируется некоммерческая лицензия: разрешено личное изучение, исследования и некоммерческое использование; коммерческое использование, хостинг и распространение требуют отдельного письменного разрешения. В метаданных Cargo пока указано `license = "MIT"`, а файла `LICENSE` в репозитории нет; перед официальным релизом текст лицензии необходимо привести в соответствие.
