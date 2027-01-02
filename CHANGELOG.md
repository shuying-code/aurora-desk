# Changelog

All notable changes to `aurora-desk` will be documented in this file.

## [Unreleased]

### Added
- `.github/ISSUE_TEMPLATE/` (Bug / Feature / Question + config) and `PULL_REQUEST_TEMPLATE.md`.
- Community & engineering files: `CONTRIBUTING.md`, `CODE_OF_CONDUCT.md`, `SECURITY.md`, `.editorconfig`, `.gitattributes`.

## [0.1.0] - 2026-12

### Added
- 11-member Cargo Workspace refactor (`crates/`, `aurora-server/`, `aurora-client/`, `web-core/`, `aurora-android/`).
- `Noise_XXpsk3_25519_ChaChaPoly_BLAKE2s` E2EE handshake with Argon2id PSK derivation.
- Built-in UDP rendezvous / STUN + QUIC (Quinn) P2P with automatic WebSocket relay fallback.
- Windows WGC capture, 64x64 dirty-tile updates, `wgpu` DX12 rendering, optional FFmpeg H.264 pipeline with graceful shutdown and Job Object guard (PR #1).
- Bidirectional text/image clipboard sync, encrypted streaming file transfer (SHA-256 verified), local recording, system tray, and online lockout.
- Unified GitHub Actions `Release Build` workflow with automated `vXX.YY.ZZ` releases.