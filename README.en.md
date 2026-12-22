# ZhuYe Mobile

A pure-Rust native mobile client for the **remote-connect (Tailscale) service** of [ZhuYe Desktop](../ZhuYe-Desktop).
It renders its UI directly with [GPUI](https://github.com/zed-industries/zed/tree/main/crates/gpui),
[gpui-mobile](https://github.com/itsbalamurali/gpui-mobile) and [gpui-kit](https://github.com/longbridge/gpui-kit),
targets **iOS and Android**, and matches the feature set of the desktop's embedded mobile PWA.
**iOS and Android are the only release targets**; macOS is used for local development and testing only (preview
window) — no macOS release.

The phone is a **controller and display only**: no models and no agent run on it. Every session, file, Git and terminal
operation goes to the desktop's `zhuye-remote-host` (the sidecar of the `remote-connect` plugin, listening on `:4732`).

## Features

- **Devices** — paste the desktop pairing link (`http(s)://host:port/mobile?token=…`) or enter address and token manually;
  test with `GET /status`; edit/remove; deep link `zhuye://add?url=<encoded pairing link>`. Peers live in `peers.json`
  inside the app's private data directory.
- **Sessions** — desktop summary (`/mobile/api/bootstrap`), live sessions, workspace picker, paginated history
  (“load more”), new session. After the desktop assigns an id, reconnecting a new session resumes that same session.
  A live session marked read-only (the desktop is viewing another remote host) loads the snapshot only and does not
  open the session stream. Device and chat screens have a manual refresh. The chat view replays a snapshot and then streams `Event`s over WS `/v1/ws/session`:
  user/assistant messages, thinking, tool calls and results (collapsible), errors, system notices. Actions: send, steer,
  interrupt, compact, rename, cycle permission mode. Pending interactions: tool/hook approvals (approve once / allow for
  session / deny), plan approval, questions (single/multi select plus a per-question custom note, skippable), free-form
  input, MCP elicitation. Denying an approval may include a reason; an empty reason falls back to the default mobile deny text. The WS reconnects with exponential backoff and re-syncs the snapshot; returning to the
  foreground refreshes the current screen. Assistant replies, thinking text and tool args/output have one-tap copy.
- **Workspace** — file browser (`max_depth: 1`, drill-down), preview, in-place edit and save when writable; content search
  (up to 200 hits); Git status (colored porcelain codes), working-tree diff, stage/unstage, commit, recent log.
- **Terminal** — VT parsing and a custom-drawn monospace grid built on `alacritty_terminal` (16/256/true color, bold,
  italic, underline, inverse, wide characters, scrollback, alternate screen, cursor styles). PTY WebSocket with automatic
  `Resize`, line input plus a quick-key bar (Ctrl+C, Ctrl+D, Esc, Tab, arrows, copy visible screen, clear) and reconnect.
- **Mobile UX** — the Android system back key collapses the keyboard, pops navigation, and moves the app to the
  background at the root; layout avoids notches, the home indicator and the soft keyboard.

## Architecture

```
Phone: Tailscale app (same account as desktop → no token needed)
  ZhuYe-Mobile (Rust / GPUI)
   ├ zhuye-mobile-app   GPUI views: devices / sessions / workspace / terminal
   └ zhuye-mobile-core  GUI-free: pairing, storage, HTTP, WS, event reducer (dedicated tokio thread)
            │  tailnet (WireGuard)
            ▼
Desktop zhuye-remote-host :4732 ──IPC──▶ ZhuYe-Desktop
```

See [docs/architecture.md](docs/architecture.md) for modules, threading and protocol notes.

## Quick start

### Prerequisites

- macOS (required for iOS), Rust stable 1.100+ via `rustup` (see `rust-toolchain.toml`).
- **Xcode** 15+: install from the App Store, launch it once, then `sudo xcode-select -s /Applications/Xcode.app`
  (needs admin rights, not handled by scripts).
- Everything else in one command (no sudo; installs into `~/.zhuye-mobile-tools` and `~/Library/Android/sdk`):

```bash
scripts/bootstrap-env.sh
```

This adds the iOS/Android rustup targets and installs `cargo-ndk`, `xcodegen`, Temurin JDK 17, and the Android SDK
(cmdline-tools, `platform-tools`, `platforms;android-34`, `build-tools;34.0.0`, `build-tools;36.0.0`, `ndk;27.3.13750724`, emulator and a
system image). It is idempotent; pass `--with-android`, `--with-jdk` or `--with-xcodegen` to install a single piece.

### Desktop preview (no simulator needed; development only — no macOS release)

Same UI code as mobile, in a phone-sized macOS window. `--mock` also starts the bundled mock sidecar on port 4733:

```bash
scripts/run-macos.sh --mock
ZHUYE_MOBILE_OPEN=chat:11111111-1111-4111-8111-111111111111 scripts/run-macos.sh --mock   # jump to a screen
```

Seed variables (desktop only): `ZHUYE_MOBILE_PEER`, `ZHUYE_MOBILE_OPEN`, `ZHUYE_MOBILE_SEND`, `ZHUYE_MOBILE_SEARCH`,
`ZHUYE_MOBILE_WORKSPACE` — values in [AGENTS.md](AGENTS.md#验证种子macos-预览与自动化截图). The mock sidecar can also run on its own:
`cargo run -p zhuye-mobile-core --example mock_sidecar -- --port 4733` (`--lan` binds `0.0.0.0`), then add the peer
`http://127.0.0.1:4733` in the app.

### Android

```bash
scripts/build-android.sh --emulator --screenshot /tmp/android.png   # auto-detect emulator ABI (arm64-v8a / x86_64) & launch
scripts/build-android.sh                                           # arm64-v8a, install & launch on a USB device
scripts/build-android.sh --release --no-run                        # build the release APK only
```

Pipeline: `cargo ndk` builds `libzhuye_mobile_app.so` → `./gradlew assembleDebug|Release` → `adb install -r` → launch
`com.asketisch.zhuyemobile/dev.gpui.mobile.GpuiActivity`. Logs: `adb logcat -s zhuye-mobile`.
For LAN debugging run `adb reverse tcp:4732 tcp:4732` and add `http://127.0.0.1:4732`.

### iOS

```bash
scripts/build-ios.sh --simulator --screenshot /tmp/ios.png   # simulator, no signing
scripts/build-ios.sh --device                                # device, needs a team
DEVELOPMENT_TEAM=XXXXXXXXXX scripts/build-ios.sh --device    # or pass the team via env
```

Pipeline: `cargo build --lib --target <triple>` → `xcodegen generate` (`platform/ios/project.yml`) → `xcodebuild` →
`xcrun simctl install/launch` (or `devicectl`) → optional screenshot. The simulator triple follows the host architecture
(Apple Silicon: `aarch64-apple-ios-sim`, Intel: `x86_64-apple-ios`; device: `aarch64-apple-ios`) and is passed to
XcodeGen as `ZHUYE_RUST_TARGET` / `ZHUYE_ARCHS`.

## Connecting to the desktop

1. Enable the `remote-connect` plugin on ZhuYe Desktop (turn on the mobile control endpoint; enable workspace sharing and
   remote write if you need files and the terminal).
2. Join the same Tailscale account on the phone, open the app → “添加设备”, then paste the pairing link
   (`http://<desktop tailnet IP or MagicDNS name>:4732/mobile?token=…`) or fill in address/token and “测试连接”.
3. Open the device to see the summary, live sessions, workspaces and history.

## Development

```bash
scripts/check.sh   # cargo fmt --check + clippy (--workspace --all-targets) + cargo test --workspace
```

Conventions, invariants, protocol notes and platform hints are in [AGENTS.md](AGENTS.md) (Chinese).
CI (`.github/workflows/ci.yml`): macOS runs checks + iOS simulator build; Ubuntu builds Android arm64.
Release dry-run (`.github/workflows/release.yml`): run `release` manually from Actions, or push a `v*` tag.
The dry-run builds an Android release APK and an iOS simulator release bundle and writes checksums; only a tag creates a GitHub Release. Release signing is not configured yet.

## Known limitations

- No voice input or browser-based QR sharing; no QR scanning (pairing is paste link / manual entry / `zhuye://` deep link).
- Tokens are stored in `peers.json` inside the app sandbox, not in Keychain/Keystore.
- iOS suspends the app in the background and drops the WebSocket; it reconnects and re-fetches the snapshot on foreground.
- No AAB/release signing, biometric lock, approval push notifications; UI is Chinese only.

## License

Apache-2.0, see [LICENSE](LICENSE). Third-party sources and licenses: [NOTICE](NOTICE).
