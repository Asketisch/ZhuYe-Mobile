# 烛夜移动端 ZhuYe Mobile

<p align="center"><img src="platform/ios/Assets.xcassets/AppIcon.appiconset/AppIcon-1024.png" alt="ZhuYe Mobile 图标" width="96"></p>

<p align="center">“折烛夜一花，倾与二君子尝。”<br><sub>——《纂异记·嵩岳嫁女》</sub></p>

<p align="center">
  <a href="https://github.com/Asketisch/ZhuYe-Mobile/actions/workflows/ci.yml"><img src="https://github.com/Asketisch/ZhuYe-Mobile/actions/workflows/ci.yml/badge.svg" alt="CI 状态"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-Apache--2.0-blue?style=flat-square" alt="许可证：Apache-2.0"></a>
  <a href="#快速开始"><img src="https://img.shields.io/badge/platform-iOS%20%7C%20Android-2ea44f?style=flat-square" alt="支持平台"></a>
  <a href="#快速开始"><img src="https://img.shields.io/badge/arch-arm64-2ea44f?style=flat-square" alt="支持架构"></a>
  <img src="https://img.shields.io/badge/GPUI-0.3%20%2B%20gpui--mobile-orange?style=flat-square" alt="GPUI 原生 GPU 渲染">
  <img src="https://img.shields.io/badge/Rust-core%20%2B%20UI-dea584?style=flat-square" alt="纯 Rust 核心与界面">
  <a href="https://github.com/Asketisch/ZhuYe-Mobile/releases/latest"><img src="https://img.shields.io/github/downloads/Asketisch/ZhuYe-Mobile/total?style=flat-square&label=release%20downloads" alt="Release 总下载量"></a>
  <a href="https://github.com/Asketisch/ZhuYe-Mobile/stargazers"><img src="https://img.shields.io/github/stars/Asketisch/ZhuYe-Mobile?style=flat-square&label=stars" alt="GitHub Stars"></a>
</p>

<p align="center">
  <b>中文</b> · <a href="README.en.md">English</a>
</p>

> [ZhuYe-Desktop](https://github.com/Asketisch/ZhuYe-Desktop) **remote-connect（Tailscale）服务**的纯 Rust 原生移动客户端：基于 [GPUI](https://github.com/zed-industries/zed/tree/main/crates/gpui) + [gpui-mobile](https://github.com/itsbalamurali/gpui-mobile) + [gpui-kit](https://github.com/longbridge/gpui-kit) 原生渲染，**发布平台只有 iOS 与 Android**（macOS 仅作本机开发预览载体，不发布 macOS 版本）。

---

## 项目说明

手机端只做**控制端与显示器**：不在手机上跑模型、不跑 agent、不做推理。所有会话、文件、搜索、Git 与终端操作都经 Tailscale 私有网络发往桌面端的 `zhuye-remote-host`（`remote-connect` 扩展提供的服务，默认监听 `:4732`），由桌面端执行并流式回传。

---

## 家族项目

| 项目 | 简述 | 开源地址 |
|---|---|---|
| ZhuYe | AI agent 运行时框架 | https://github.com/Asketisch/ZhuYe |
| ZhuYe-CLI | 跑在终端内的 ZhuYe Harness | https://github.com/Asketisch/ZhuYe-CLI |
| ZhuYe-Desktop | 纯 Rust + GPUI 原生桌面应用 | https://github.com/Asketisch/ZhuYe-Desktop |
| ZhuYe-Mobile | remote-connect（Tailscale）纯 Rust 原生移动客户端（本仓库） | https://github.com/Asketisch/ZhuYe-Mobile |

---

## 功能特性

### 设备与安全配对

- **原生相机扫码**：iOS（`AVFoundation`）与 Android（`Camera2` + 纯 Java 离线 `ZXing`）原生扫码页，支持权限引导、手电筒与震动反馈
- **多种配对方式**：相机扫码、粘贴配对链接（`http(s)://主机:端口/mobile?token=…`）、手动填写地址与口令，以及 `zhuye://add?url=<编码后的配对链接>` 深链直达
- **鉴权持久化**：访问口令安全存入系统密钥库（iOS Keychain / Android Keystore AES-256-GCM），启动自动迁移旧版 `peers.json` 明文口令；桌面预览回退 `0o600` 的 `peers.json`
- **防误覆盖与快速重连**：重扫不带 token 的二维码时保留本机已保存口令与自定义名称；遇 `401` 在设备详情页提供「更新口令 / 重新扫码」直达入口

### 会话与控制

- 桌面端摘要（`GET /mobile/api/bootstrap`：在线状态、信任模式、读写与共享能力）、实时会话列表、横滑工作区胶囊切换与分页历史会话（「加载更多」）
- 新建会话在桌面端分配 id 后记住会话标识，断线重连仍回到同一会话；`slot=remote` 的只读远端会话仅拉取快照，不挂会话流
- 快照回放 + WS `/v1/ws/session` 实时流式归约：全宽 Markdown 助手回复（`1.58` 行高，复制按钮下沉）、暖暗用户气泡、克制思考块、单行工具调用卡片与凹陷 `#151514` 可滚动参数/输出区
- 单行横滑轻量操作条：发送、引导（steer）、停止、压缩上下文、重命名对话框、循环切换权限模式（自动 / 询问 / 计划）
- 断线自动指数退避重连并重拉快照；回到前台自动刷新；助手回复、思考过程与工具参数/输出支持一键复制

### 审批与问答交互

- 抬升卡片 + `3px` 语义色左竖条（高风险红、常规琥珀），停靠高度上限为视口一半、区内可滚
- **工具 / Hook 审批**：批准一次 / 本会话允许 / 拒绝（拒绝原因可选填，留空默认「用户在移动端拒绝」）
- **计划审批**：自动模式执行 / 逐项确认 / 退回修订
- **结构化选择题**：原生触控单选圆点 / 多选方框行 + 每题「自定义补充（可选）」，支持整体提交或跳过
- **自由文本询问**与 **MCP 交互**（表单整体同意/拒绝、链接展示）

### 工作区与 Git

- **文件浏览**：`max_depth: 1` 逐级钻取，等宽路径条、分组目录列表（暖琥珀文件夹、按扩展名着色的文件图标、右对齐等宽体积）
- **文件预览与编辑**：一体式单层顶栏（返回、文件名、未保存琥珀点、复制/编辑或取消/保存），单行等宽元信息条，凹陷 `#151514` 虚拟化编辑器；二进制与截断文件自动只读
- **内容搜索**：胶囊搜索栏 + 圆形琥珀按钮，最多返回 200 条命中，结果卡附琥珀 `:行号` 胶囊与代码片段，点击直达预览
- **Git 工作流**：分支摘要卡（上游、领先/落后计数、右上角刷新），改动拆分为「已暂存」与「未暂存」分组卡片，凹陷 `#151514` Diff 面板（增删行 14% 柔和底色、12px 等宽横滑），支持暂存/取消暂存、提交与最近提交记录

### 远程终端与移动端设计

- **Warm Graphite 设计系统**：对齐 `ZhuYe-Desktop` 暖石墨暗色（`#1a1a1a` 画布、`#232322` 顶栏、`#242423` 卡片、`#151514` 凹陷终端/代码底、`#e8b46b` 暖琥珀强调色）与悬浮胶囊轻提示
- **一体式单层顶栏**：会话、终端与文件页均自带 48px 单层顶栏（含返回按钮），消除双层顶栏堆叠并无缝贴合安全区
- **真实等宽字体探测**：运行时经哨兵字体比对自动选择平台等宽字体（Android `Roboto Mono` / `Droid Sans Mono`，iOS/macOS `Menlo` / `SF Mono`），避免 Android 回退到比例字体 `Roboto`
- **自绘终端体验**：基于 `alacritty_terminal` 的 VT 解析与网格绘制，定制 Warm Graphite ANSI 16 色与 256 色/真彩色、宽字符、回滚缓冲、备用屏；支持 `A- / A+` 实时字号缩放（`9.0..=18.0`，移动端默认 `11.5px` / 桌面预览 `12.5px`）、高对比琥珀反显块状光标、点击画布聚焦键盘、回看历史时浮层「回到底部」胶囊、顶栏一键复制可见区域
- **单行横滑实体键帽条**：`Esc`、`Tab`、`^C`、`^D`、↑/↓/←/→、`|`、`/`、`-`、`~`、`Home`、`End`、`清屏`，配合胶囊命令输入与圆形暖琥珀发送按钮，断线可重连
- **系统交互**：Android 返回键优先收起软键盘 → 退一级导航 → 根屏退到后台；布局避让刘海、Home 指示条与软键盘

---

## 环境要求

- **Rust**：stable 1.100+（见 `rust-toolchain.toml`）
- **iOS 构建**（需 macOS）：Xcode 15+（安装后启动一次并执行 `sudo xcode-select -s /Applications/Xcode.app`）、`xcodegen`
- **Android 构建**：Temurin JDK 17、Android SDK（`platform-tools`、`platforms;android-34`、`build-tools;34.0.0`、`build-tools;36.0.0`、`ndk;27.3.13750724`）、`cargo-ndk`
- **运行依赖**：手机与桌面端需登录同一 Tailscale 账号（或使用可路由的回环/局域网调试配置）

---

## 快速开始

### 0. 一键准备构建工具（macOS，无需 sudo）

装入 `~/.zhuye-mobile-tools` 与 `~/Library/Android/sdk`（可重复执行，已就绪自动跳过；也支持 `--with-android` / `--with-jdk` / `--with-xcodegen`）：

```bash
scripts/bootstrap-env.sh
```

### 1. 本机预览（仅开发调试，不发布 macOS）

与移动端同一份界面代码，`--mock` 同步启动内置模拟服务端（`127.0.0.1:4733`）：

```bash
scripts/run-macos.sh --mock

# 直达某屏（示例：会话页）：
ZHUYE_MOBILE_OPEN=chat:11111111-1111-4111-8111-111111111111 scripts/run-macos.sh --mock
```

验证种子环境变量（仅非移动端生效）：`ZHUYE_MOBILE_PEER`、`ZHUYE_MOBILE_OPEN`、`ZHUYE_MOBILE_SEND`、`ZHUYE_MOBILE_SEARCH`、`ZHUYE_MOBILE_WORKSPACE`，完整说明见 [AGENTS.md](AGENTS.md#验证种子macos-预览与自动化截图)。

模拟服务端也可单独运行：`cargo run -p zhuye-mobile-core --example mock_sidecar -- --port 4733`（加 `--lan` 监听 `0.0.0.0`）。

### 2. Android

```bash
scripts/build-android.sh --emulator --screenshot /tmp/android.png   # 自动匹配模拟器 ABI 并启动
scripts/build-android.sh                                           # arm64-v8a 安装到 USB 真机并启动
scripts/build-android.sh --release --no-run                        # 仅构建 Release APK
```

流程：`cargo ndk` 编 `libzhuye_mobile_app.so` → `./gradlew assembleDebug|Release` → `adb install -r` → 启动 `com.asketisch.zhuyemobile/dev.gpui.mobile.GpuiActivity`。日志：`adb logcat -s zhuye-mobile`。局域网调试可执行 `adb reverse tcp:4732 tcp:4732` 后添加 `http://127.0.0.1:4732`（连接真实桌面端 `remote-connect` 扩展时，回环地址同样需要填写访问口令；连接 `mock_sidecar` 时可按需传 `--token <口令>`）。

### 3. iOS

```bash
scripts/build-ios.sh --simulator --screenshot /tmp/ios.png   # 模拟器，无需签名
scripts/build-ios.sh --device                                # 真机，需开发者团队
DEVELOPMENT_TEAM=XXXXXXXXXX scripts/build-ios.sh --device    # 或通过环境变量指定团队
```

流程：`cargo build --lib --target <三元组>` → `xcodegen generate`（`platform/ios/project.yml`）→ `xcodebuild` → `simctl` / `devicectl` 安装启动。模拟器架构随宿主机自动选择（Apple Silicon `aarch64-apple-ios-sim`，Intel `x86_64-apple-ios`；真机 `aarch64-apple-ios`）。日志：`xcrun simctl spawn booted log stream --predicate 'process == "ZhuYeMobile"'`。

---

## 连接桌面端

1. 在 `ZhuYe-Desktop` 安装并启用 `remote-connect` 扩展，开启远程连接 / 移动端控制端点（需要文件与终端时开启工作区共享与远程写入）。
2. 手机连上同一账号的 Tailscale，打开 ZhuYe Mobile → 点击「扫码添加设备」：
   - 直接扫描桌面端二维码（若桌面端需要口令校验，请开启「二维码包含 Token」后再扫，或手动补填一次）；
   - 也可粘贴配对链接 `http://<桌面端 Tailscale IP 或 MagicDNS>:4732/mobile?token=…`、手动输入地址或通过 `zhuye://add?url=…` 深链唤起。
3. 探测通过后保存，鉴权自动写入系统密钥库，下次直接点击设备卡片即可进入。

---

## 架构概览

```text
手机：官方 Tailscale App（与桌面同账号，默认免 token）
  ZhuYe-Mobile（Rust / GPUI）
   ├ zhuye-mobile-app   GPUI 界面（theme / shell / peers / session / workspace / terminal）
   └ zhuye-mobile-core  零 GUI：配对、存储、tokio 运行时、HTTP/WS 客户端、事件归约、ops
            │  tailnet（WireGuard 加密）
            ▼
桌面 zhuye-remote-host :4732 ──IPC──▶ ZhuYe-Desktop
```

- **鉴权**：`Authorization: Bearer <token>`（原生 HTTP 与 WS 握手均经请求头传递，避免口令进入 URL；服务端仍兼容 `?token=` 与 Cookie 给浏览器 PWA 使用）。默认 `same-user-auto` 信任模式下，同账号 Tailscale 设备免口令。
- **探测与降级**：握手探测 `GET /status`，摘要与实时会话走 `GET /mobile/api/bootstrap`；桌面端关闭移动端控制端点时自动降级为仅历史会话。
- **权限边界**：写操作与终端受桌面端 `allow_remote_write` 与 `share_workspaces` 约束；所有 HTTPS/WSS 强制 `rustls-tls-webpki-roots` 校验。

详细线程模型、协议备忘与测试策略见 [`docs/architecture.md`](docs/architecture.md)。

---

## 目录结构

```text
ZhuYe-Mobile/
├── crates/
│   ├── zhuye-mobile-core/       # 零 GUI 核心：协议镜像、配对、存储、HTTP/WS、事件归约、ops、mock_sidecar
│   └── zhuye-mobile-app/        # GPUI 界面（theme / ui/{shell,peers,session,workspace,terminal}）、平台入口与预览
│       └── src/ui/
│           ├── shell/           # 屏幕栈、条件顶栏、悬浮胶囊 toast、深链/扫码分发
│           ├── peers/           # peers_view · add_peer · add_peer_cards · add_peer_dialogs
│           ├── session/         # chat_view · chat_stream · composer · chat_items · pending_dock/ · peer_detail/{mod,sections,sessions}
│           ├── workspace/       # files_view · file_view · search_view · diff · git/{mod,rows}
│           └── terminal/        # vt · palette · term_render · term_screen · term_view · input_bar
├── platform/
│   ├── ios/                     # App.swift · QrScanner.swift · CredentialStore.swift · Info.plist · project.yml
│   └── android/gradle/          # GpuiActivity 宿主、QrScannerActivity.java、TokenStore.java、图标、NotoColorEmoji.ttf
├── scripts/                     # bootstrap-env.sh · build-ios.sh · build-android.sh · run-macos.sh · check.sh · env.sh
├── docs/architecture.md         # 架构、线程模型与协议说明
├── AGENTS.md                    # 开发指南与红线（改代码前必读）
└── .github/workflows/{ci,release}.yml  # 持续集成与发布预演
```

---

## 开发与 CI

```bash
scripts/check.sh                       # cargo fmt --check + clippy（--locked --workspace --all-targets）+ cargo test --locked --workspace
cargo test -p zhuye-mobile-core        # 核心 crate 零 GUI，可在 Linux/macOS 直接单测
```

- **CI（`.github/workflows/ci.yml`）**：推送 `main`（忽略纯文档改动）、PR 或手动派发时跑静态检查、`zhuye-mobile-core` clippy + 单测，以及 macOS 上的 `zhuye-mobile-app` clippy + 单测（不占用耗时双端打包资源）。
- **发版前预检与正式发版（`.github/workflows/release.yml`）**：
  - 手动在 Actions 页运行 `release`（`workflow_dispatch`）执行完整预检：前置门禁 → Android arm64 Release APK（含签名校验、Gradle 缓存与镜像防 429）+ iOS 真机静态库 / 模拟器 Release `.app`（默认跳过重复的全量 `scripts/check.sh --no-fmt`，可勾选 `run_full_check` 开启）→ 校验产物并输出 `SHA256SUMS.txt` 与预演摘要（不创建 Release）。
  - 确认无误后推送 `git tag v<版本> && git push origin v<版本>` 自动执行同套门禁、校验 tag 与版本号一致并创建 GitHub Release。Android 推送 `v*` tag 发版**必须**配齐 `ANDROID_KEYSTORE_BASE64` / `ANDROID_KEYSTORE_PASSWORD` / `ANDROID_KEY_ALIAS` / `ANDROID_KEY_PASSWORD` Secrets 走正式签名（缺失会直接失败）；仅手动预检与本地未配置时回退 debug keystore 签名（可直接安装；跨签名覆盖升级前需先卸载旧包）。

---

## 路线图

| 阶段 | 功能切片 | 状态 |
|---|---|---|
| **v0.1** | 配对连接、会话流式、审批/问答/计划/MCP、文件预览编辑、搜索、Git 暂存提交、VT 终端 | ✅ 已完成 |
| **v0.2** | 原生相机扫码（iOS AVFoundation / Android Camera2 + ZXing）与 Keychain / Keystore 鉴权持久化 | ✅ 已完成 |
| **v0.3** | Warm Graphite 暗色设计系统、真实等宽字体探测、一体式单层顶栏、终端缩放与横滑键帽栏、分组工作区与 Git Diff | ✅ 已完成 |
| **后续规划** | AAB 与 iOS 发布签名、生物锁、待审批推送通知、英文界面与亮色主题 | 📅 已规划 |

---

## 已知限制

- 不实现 PWA 的语音输入与浏览器端二维码分享。
- 桌面端默认不开启「二维码包含 Token」；若桌面端使用需要口令的信任模式，请开启后再扫码或手动补填一次（重扫无 token 二维码时本机已保存口令会自动保留）。
- iOS 进入后台会挂起进程并断开 WebSocket，回到前台自动重连并重拉快照。
- 未做 AAB、iOS 发布签名、生物锁、待审批推送通知与英文界面；Android `v*` tag 发版要求配置正式签名 Secrets，仅手动预检与本地未配置时回退 debug keystore 签名。
- 真机 arm64 为主要目标；Android 模拟器受 `gpui-mobile` 已知限制（Vulkan→GLES 回退、Activity 重建 panic，清单已通过 `configChanges` 规避重建）。

---

## 文档导航

| 文档 | 用途 |
|---|---|
| [`README.md`](README.md) | 中文主文档（本文件） |
| [`README.en.md`](README.en.md) | English documentation |
| [`docs/architecture.md`](docs/architecture.md) | 架构、模块分工、线程模型、协议与测试策略 |
| [`AGENTS.md`](AGENTS.md) | 仓库开发指南、红线与验证种子 |
| [`NOTICE`](NOTICE) · [`platform/ios/NOTICE.md`](platform/ios/NOTICE.md) | 第三方来源与许可说明 |
| [`LICENSE`](LICENSE) | Apache-2.0 许可证 |

---

## 许可证

[Apache-2.0](LICENSE) — 第三方来源与许可见 [`NOTICE`](NOTICE) 与 [`platform/ios/NOTICE.md`](platform/ios/NOTICE.md)。
