# ZhuYe Mobile

<p align="center"><img src="platform/ios/Assets.xcassets/AppIcon.appiconset/AppIcon-1024.png" alt="ZhuYe Mobile icon" width="96"></p>

<p align="center">“折烛夜一花，倾与二君子尝。”<br><sub>— <i>Zuan Yi Ji</i></sub></p>

<p align="center">
  <a href="https://github.com/Asketisch/ZhuYe-Mobile/actions/workflows/ci.yml"><img src="https://github.com/Asketisch/ZhuYe-Mobile/actions/workflows/ci.yml/badge.svg" alt="CI Status"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-Apache--2.0-blue?style=flat-square" alt="License: Apache-2.0"></a>
  <a href="#quick-start"><img src="https://img.shields.io/badge/platform-iOS%20%7C%20Android-2ea44f?style=flat-square" alt="Platforms"></a>
  <a href="#quick-start"><img src="https://img.shields.io/badge/arch-arm64-2ea44f?style=flat-square" alt="Architecture"></a>
  <img src="https://img.shields.io/badge/GPUI-0.3%20%2B%20gpui--mobile-orange?style=flat-square" alt="GPUI Native Rendering">
  <img src="https://img.shields.io/badge/Rust-core%20%2B%20UI-dea584?style=flat-square" alt="Rust Core and UI">
  <a href="https://github.com/Asketisch/ZhuYe-Mobile/releases/latest"><img src="https://img.shields.io/github/downloads/Asketisch/ZhuYe-Mobile/total?style=flat-square&label=release%20downloads" alt="Release Downloads"></a>
  <a href="https://github.com/Asketisch/ZhuYe-Mobile/stargazers"><img src="https://img.shields.io/github/stars/Asketisch/ZhuYe-Mobile?style=flat-square&label=stars" alt="GitHub Stars"></a>
</p>

<p align="center">
  <a href="README.md">中文</a> · <b>English</b>
</p>

> A pure-Rust native mobile client for the **remote-connect (Tailscale) service** of [ZhuYe-Desktop](https://github.com/Asketisch/ZhuYe-Desktop). Rendered directly with [GPUI](https://github.com/zed-industries/zed/tree/main/crates/gpui) + [gpui-mobile](https://github.com/itsbalamurali/gpui-mobile) + [gpui-kit](https://github.com/longbridge/gpui-kit). **iOS and Android are the only release targets** (macOS is used for local preview and testing only — no macOS release).

---

## Overview

The phone is a **controller and display only**: no models and no agent run on device. All session, file, search, Git, and terminal operations are sent over your Tailscale network to the desktop's `zhuye-remote-host` (provided by the `remote-connect` plugin, listening on `:4732`).

---

## Family projects

| Project | Description | Repository |
|---|---|---|
| ZhuYe | AI agent runtime framework | https://github.com/Asketisch/ZhuYe |
| ZhuYe-CLI | ZhuYe harness in the terminal | https://github.com/Asketisch/ZhuYe-CLI |
| ZhuYe-Desktop | Pure-Rust GPUI native desktop app | https://github.com/Asketisch/ZhuYe-Desktop |
| ZhuYe-Mobile | Pure-Rust native mobile client for remote-connect (this repo) | https://github.com/Asketisch/ZhuYe-Mobile |

---

## Features

- **Devices & secure pairing**: native camera QR scanning (iOS `AVFoundation`, Android `Camera2` + offline `ZXing`), paste pairing link (`http(s)://host:port/mobile?token=…`), manual entry, and `zhuye://add?url=<encoded link>` deep link. Tokens persist in **iOS Keychain / Android Keystore (AES-256-GCM)** with automatic migration from legacy plaintext `peers.json`. Tokenless re-scans preserve saved tokens and labels, and `401` errors expose a quick re-auth action on the device screen.
- **Sessions & streaming**: desktop summary (`/mobile/api/bootstrap`), live sessions, workspace pills, paginated history, new session resume, read-only remote slot handling, snapshot replay + WS `/v1/ws/session` streaming, full-width Markdown assistant messages with bottom copy buttons, warm user bubbles, collapsible thinking blocks, compact tool cards with recessed `#151514` payload blocks, scrollable action chips (send, steer, stop, compact, rename, permission mode cycle), exponential-backoff reconnect, and foreground refresh.
- **Pending interactions**: elevated cards with a `3px` semantic left accent bar — tool/hook approvals (approve once / allow for session / deny with optional reason), plan approvals, native radio/checkbox questions with per-question custom notes and skip, free-form input prompts, and MCP elicitations.
- **Workspace & Git**: directory browser (`max_depth: 1`, extension-tinted file icons), unified file preview/editor with save, content search (up to 200 hits), Git branch card, staged/unstaged grouped entries, recessed `#151514` diff panel with 14% add/remove tint, stage/unstage, commit, and commit log.
- **Terminal & mobile design**: Warm Graphite dark palette (`#1a1a1a` canvas, `#e8b46b` warm amber accent) matching `ZhuYe-Desktop`, unified single-layer 48px headers on Chat/Terminal/File, runtime platform monospace font probing (fixing Android proportional `Roboto` fallback), `alacritty_terminal` VT with curated ANSI 16 colors, live `A- / A+` zoom (`9.0..=18.0`), high-contrast amber inverted block cursor, tap-to-focus canvas, floating scrollback pill, single-row horizontally scrollable keycap bar (`Esc`, `Tab`, `^C`, `^D`, arrows, symbols, `Home`, `End`, clear) + header copy, pill command input, Android back-key priority, and notch/keyboard avoidance.

---

## Requirements

- Rust stable 1.100+ (see `rust-toolchain.toml`)
- **iOS** (macOS host): Xcode 15+ (`sudo xcode-select -s /Applications/Xcode.app`) and `xcodegen`
- **Android**: Temurin JDK 17, Android SDK (`platform-tools`, `platforms;android-34`, `build-tools;34.0.0`, `build-tools;36.0.0`, `ndk;27.3.13750724`), `cargo-ndk`
- Same Tailscale account on phone and desktop (or loopback/LAN debugging setup)

---

## Quick start

### Prerequisites (macOS, no sudo)

Installs targets, `cargo-ndk`, `xcodegen`, JDK 17, and Android SDK into `~/.zhuye-mobile-tools` and `~/Library/Android/sdk`:

```bash
scripts/bootstrap-env.sh
```

### Desktop preview (development only — no macOS release)

```bash
scripts/run-macos.sh --mock
ZHUYE_MOBILE_OPEN=chat:11111111-1111-4111-8111-111111111111 scripts/run-macos.sh --mock
```

Seed variables (`ZHUYE_MOBILE_PEER`, `ZHUYE_MOBILE_OPEN`, `ZHUYE_MOBILE_SEND`, `ZHUYE_MOBILE_SEARCH`, `ZHUYE_MOBILE_WORKSPACE`) are documented in [AGENTS.md](AGENTS.md#验证种子macos-预览与自动化截图). The mock sidecar also runs standalone: `cargo run -p zhuye-mobile-core --example mock_sidecar -- --port 4733`.

### Android

```bash
scripts/build-android.sh --emulator --screenshot /tmp/android.png   # auto-detect emulator ABI & launch
scripts/build-android.sh                                           # arm64-v8a on USB device
scripts/build-android.sh --release --no-run                        # build release APK only
```

Logs: `adb logcat -s zhuye-mobile`. For LAN debugging, run `adb reverse tcp:4732 tcp:4732` and add `http://127.0.0.1:4732` (real desktop `remote-connect` requires a Bearer token on loopback; `mock_sidecar` accepts an optional `--token <TOKEN>`).

### iOS

```bash
scripts/build-ios.sh --simulator --screenshot /tmp/ios.png   # simulator, no signing
scripts/build-ios.sh --device                                # device, requires signing team
DEVELOPMENT_TEAM=XXXXXXXXXX scripts/build-ios.sh --device
```

Logs: `xcrun simctl spawn booted log stream --predicate 'process == "ZhuYeMobile"'`.

---

## Connecting to the desktop

1. Enable the `remote-connect` plugin on `ZhuYe-Desktop` (turn on the mobile control endpoint; enable workspace sharing and remote write for files and terminal).
2. Join the same Tailscale account on your phone, open ZhuYe Mobile → scan the desktop QR code (enable "Include Token in QR" on desktop if your trust mode requires a token, or enter it once manually).
3. Save after the connection probe succeeds — credentials persist in the OS keystore so subsequent launches connect directly.

---

## Architecture

```text
Phone: Tailscale app (same account → no token needed by default)
  ZhuYe-Mobile (Rust / GPUI)
   ├ zhuye-mobile-app   GPUI UI (theme / shell / peers / session / workspace / terminal)
   └ zhuye-mobile-core  GUI-free: pairing, storage, tokio runtime, HTTP/WS, reducer, ops
            │  tailnet (WireGuard)
            ▼
Desktop zhuye-remote-host :4732 ──IPC──▶ ZhuYe-Desktop
```

See [`docs/architecture.md`](docs/architecture.md) for module details, threading, and protocol notes.

---

## Development & CI

```bash
scripts/check.sh                   # cargo fmt --check + clippy + tests
cargo test -p zhuye-mobile-core    # GUI-free core tests (runs on Linux/macOS)
```

- **CI** (`.github/workflows/ci.yml`): runs on push to `main` (ignoring doc-only changes), PRs, and manual dispatch (`fmt`, XML/Plist + version parity + 500-line checks, `zhuye-mobile-core` clippy + unit tests, and macOS `zhuye-mobile-app` clippy + unit tests).
- **Pre-release & Release** (`.github/workflows/release.yml`): run manually (`workflow_dispatch`) for full pre-release verification (pre-release gate, Android arm64 Release APK with signature verification + Gradle cache/mirror, single-runner macOS full workspace `scripts/check.sh` + iOS device static lib & simulator release `.app`, `SHA256SUMS.txt`, and dry-run summary), then push a matching `v*` tag to publish the GitHub Release. Android `v*` tag releases **require** `ANDROID_KEYSTORE_*` secrets (failing immediately if missing); only manual pre-release runs and local builds fall back to debug keystore signing (uninstall the previous app when switching signatures).

---

## Known limitations

- No voice input or browser-based QR sharing.
- Desktop hides tokens from QR codes by default; enable it on desktop or enter the token once manually when required.
- iOS suspends the app in the background and drops the WebSocket; it reconnects and re-syncs on foreground.
- No AAB, iOS release signing, biometric lock, approval push notifications, light theme, or English UI yet.

---

## Documentation

| Document | Purpose |
|---|---|
| [`README.md`](README.md) | Primary Chinese documentation |
| [`README.en.md`](README.en.md) | English documentation (this file) |
| [`docs/architecture.md`](docs/architecture.md) | Architecture, modules, threading, and protocol notes |
| [`AGENTS.md`](AGENTS.md) | Developer guide, invariants, and preview seeds (Chinese) |
| [`NOTICE`](NOTICE) · [`platform/ios/NOTICE.md`](platform/ios/NOTICE.md) | Third-party notices |
| [`LICENSE`](LICENSE) | Apache-2.0 license |

---

## License

[Apache-2.0](LICENSE) — third-party notices in [`NOTICE`](NOTICE) and [`platform/ios/NOTICE.md`](platform/ios/NOTICE.md).
