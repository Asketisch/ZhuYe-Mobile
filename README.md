# ZhuYe Mobile

[ZhuYe 桌面端](../ZhuYe-Desktop) **remote-connect（Tailscale）服务** 的纯 Rust 原生移动客户端：用
[GPUI](https://github.com/zed-industries/zed/tree/main/crates/gpui) + [gpui-mobile](https://github.com/itsbalamurali/gpui-mobile)
+ [gpui-kit](https://github.com/longbridge/gpui-kit) 直接渲染界面，支持 **iOS 与 Android**，功能对齐桌面端内嵌的移动端 PWA。
**发布平台只有 iOS 与 Android**；macOS 仅用于本机开发调试（预览窗口），不发布 macOS 版本。

手机是**控制端与显示器**：不跑模型、不跑 agent。会话、文件、Git、终端的所有操作都发往桌面端的
`zhuye-remote-host`（`remote-connect` 扩展的 sidecar，默认监听 `:4732`），由桌面端执行。

## 功能

- **设备**：粘贴桌面端配对链接（`http(s)://主机:端口/mobile?token=…`）或手动填地址/口令；`GET /status` 测试连接；
  编辑、删除；支持深链 `zhuye://add?url=<编码后的配对链接>`。设备清单存应用私有目录 `peers.json`。
- **会话**：
  - 桌面端摘要（`/mobile/api/bootstrap`，含是否开启移动端控制端点、只读/可写、工作区共享）与实时会话列表；
  - 工作区选择、历史会话列表（分页「加载更多」）、新建会话；点开即可进入会话流（WS `/v1/ws/session`）；
  - 新建会话在桌面端分配 id 后，断线重连仍回到同一会话；桌面端正在查看远端主机时，该会话只读且不挂会话流；
  - 设备页、会话页可手动刷新；
  - 快照回放 + 实时事件流式渲染：用户/助手消息、思考、工具调用与结果（可折叠）、错误、系统提示；
  - 运行状态与权限模式显示、只读横幅；操作：发送、引导（steer）、中断、压缩、重命名、切换权限模式；
  - 待处理交互：工具审批 / Hook 审批（批准一次 / 本会话允许 / 拒绝，拒绝原因可填，留空默认「用户在移动端拒绝」）、
    计划审批、选择题（单选/多选 + 每题自定义补充，可跳过）、自由文本提问、MCP 交互（整体同意/拒绝）；
  - 断线自动重连（指数退避），重连后自动重拉快照对齐；回到前台自动刷新当前页数据；
  - 复制：助手回复（markdown 原文）、思考过程、工具参数与输出一键复制。
- **工作区**：
  - 文件浏览（`max_depth: 1`，目录钻取）、文本预览、可写且未截断时在线编辑并保存（`/v1/fs/write`）；
  - 文件内容搜索（关键词高亮，最多 200 条）；
  - Git：状态列表（porcelain 代码着色）、工作区差异（untracked 也含）、暂存/取消暂存、提交、最近提交日志。
- **终端**：基于 `alacritty_terminal` 的 VT 解析与自绘等宽网格（16 色 / 256 色 / 真彩色、粗斜下划线反显、宽字符、回滚缓冲、
  备用屏、光标样式），PTY WebSocket 双向流、按窗口尺寸自动发 `Resize`；行输入 + 快捷栏（Ctrl+C、Ctrl+D、Esc、Tab、方向键、
  复制可见区域、清屏），连接断开可重连。
- **移动端交互**：Android 系统返回键 = 收起软键盘 → 退一级导航 → 根屏退到后台；界面避让刘海 / Home 指示条 / 软键盘。

## 架构

```
手机：官方 Tailscale App（与桌面同账号，免 token）
  ZhuYe-Mobile（Rust / GPUI）
   ├ zhuye-mobile-app   GPUI 组件与视图：设备 / 会话 / 工作区 / 终端
   └ zhuye-mobile-core  零 GUI：配对、存储、HTTP、WS、事件归约（tokio 独立线程）
            │  tailnet（WireGuard 加密）
            ▼
桌面 zhuye-remote-host :4732 ──IPC──▶ ZhuYe-Desktop
```

- 鉴权：`Authorization: Bearer` 或 `?token=`（WS 只能走 query）。默认 `same-user-auto` 信任模式下，同账号 Tailscale 设备免口令。
- 握手用 `GET /status`，桌面端身份与摘要用 `GET /mobile/api/bootstrap`；桌面端关闭「移动端控制端点」时降级为仅历史会话。
- 只读 / 可写取决于桌面端的 `allow_remote_write` 与 `share_workspaces`；写操作、终端在只读时不可用。

更详细的模块说明、线程模型与协议备忘见 [docs/architecture.md](docs/architecture.md)。

## 快速开始

### 0. 环境准备

- macOS（iOS 构建必需）、Rust stable 1.100+（`rustup`，见 `rust-toolchain.toml`）。
- **Xcode**：从 App Store 安装 Xcode 15+，启动一次，然后 `sudo xcode-select -s /Applications/Xcode.app`（不在脚本范围内，需要管理员权限）。
- 其余工具一条命令装好（不需要 sudo，装在 `~/.zhuye-mobile-tools` 与 `~/Library/Android/sdk`）：

```bash
scripts/bootstrap-env.sh
```

它安装：iOS / Android 的 rustup 目标、`cargo-ndk`、`xcodegen`、Temurin JDK 17、Android SDK cmdline-tools 及
`platform-tools` / `platforms;android-34` / `build-tools;34.0.0` / `build-tools;36.0.0` / `ndk;27.3.13750724` / 模拟器与系统镜像。
可重复执行，已就绪的会跳过；也可 `--with-android` / `--with-jdk` / `--with-xcodegen` 单独装。

### 1. 本机预览（不需要模拟器；仅供开发调试，不发布 macOS）

与移动端完全同一份界面代码，在 macOS 上开一个手机尺寸的窗口；`--mock` 会顺带启动内置模拟服务端（端口 4733）：

```bash
scripts/run-macos.sh --mock
# 直达某屏：
ZHUYE_MOBILE_OPEN=chat:11111111-1111-4111-8111-111111111111 scripts/run-macos.sh --mock
```

种子环境变量（仅非移动端生效）：`ZHUYE_MOBILE_PEER`、`ZHUYE_MOBILE_OPEN`、`ZHUYE_MOBILE_SEND`、`ZHUYE_MOBILE_SEARCH`、
`ZHUYE_MOBILE_WORKSPACE`，取值见 [AGENTS.md](AGENTS.md#验证种子macos-预览与自动化截图)。

模拟服务端也可以单独跑：`cargo run -p zhuye-mobile-core --example mock_sidecar -- --port 4733`（加 `--lan` 监听 `0.0.0.0`），
然后在应用里添加设备 `http://127.0.0.1:4733`。

### 2. Android

```bash
scripts/build-android.sh --emulator --screenshot /tmp/android.png   # 自动匹配模拟器 ABI（arm64-v8a / x86_64）并启动
scripts/build-android.sh                                           # arm64-v8a，装到 USB 真机并启动
scripts/build-android.sh --release --no-run                        # 只构建 Release APK
```

脚本流程：`cargo ndk` 编 `libzhuye_mobile_app.so` → `./gradlew assembleDebug|Release` → `adb install -r` → 启动
`com.asketisch.zhuyemobile/dev.gpui.mobile.GpuiActivity`。日志：`adb logcat -s zhuye-mobile`。

- 真机连接桌面端：手机与桌面登录同一个 Tailscale 账号，在应用里添加设备即可（如 `http://100.x.y.z:4732`）。
- 用局域网调试：`adb reverse tcp:4732 tcp:4732` 后添加 `http://127.0.0.1:4732`；或直连电脑局域网 IP（桌面端需放行该信任模式）。
- 低层依赖：JDK 17（`JAVA_HOME` 或 `~/.zhuye-mobile-tools/jdk17-home`）、Android SDK/NDK（`ANDROID_HOME`，脚本自动探测）。

### 3. iOS

```bash
scripts/build-ios.sh --simulator --screenshot /tmp/ios.png   # 模拟器，无需签名
scripts/build-ios.sh --device                                # 真机，需要开发者团队
DEVELOPMENT_TEAM=XXXXXXXXXX scripts/build-ios.sh --device    # 或用环境变量指定团队
```

脚本流程：`cargo build --lib --target <三元组>` → `xcodegen generate`（`platform/ios/project.yml`）→ `xcodebuild` →
`xcrun simctl install/launch`（或 `devicectl`）→ 可选 `simctl io screenshot`。

- 模拟器三元组随本机架构：Apple Silicon 用 `aarch64-apple-ios-sim`，Intel 用 `x86_64-apple-ios`；真机为 `aarch64-apple-ios`。
  脚本按 `uname -m` 自动选择并通过 `ZHUYE_RUST_TARGET` / `ZHUYE_ARCHS` 传给 XcodeGen，无需手改。
- 真机签名：在 Xcode 里打开生成的 `platform/ios/ZhuYeMobile.xcodeproj` 为 target 选团队，或按上面传 `DEVELOPMENT_TEAM`。
- 日志：`xcrun simctl spawn booted log stream --predicate 'process == "ZhuYeMobile"'`。

## 连接桌面端

1. 在 ZhuYe 桌面端安装并启用 `remote-connect` 扩展（设置里开启远程连接 / 移动端控制端点；需要文件与终端时开启工作区共享与远程写入）。
2. 手机连上同一账号的 Tailscale，打开应用 →「添加设备」：
   - 粘贴桌面端给出的配对链接（或二维码内容）`http://<桌面端 Tailscale IP 或 MagicDNS 名>:4732/mobile?token=…`；
   - 或手动填地址与可选口令，点「测试连接」通过后保存。
3. 进入设备即可看到桌面端摘要、实时会话、工作区与历史会话。

## 开发

```bash
scripts/check.sh            # cargo fmt --check + clippy（--workspace --all-targets）+ cargo test --workspace
```

- 约定（红线、代码规范、协议要点、平台层备忘）见 [AGENTS.md](AGENTS.md)。
- 核心逻辑 `crates/zhuye-mobile-core` 不依赖 GUI，可直接 `cargo test -p zhuye-mobile-core`；模拟服务端在
  `crates/zhuye-mobile-core/examples/mock_sidecar/`，覆盖上游全部相关路由与两条 WS。
- CI（`.github/workflows/ci.yml`）：macOS 跑检查 + iOS 模拟器构建；Ubuntu 跑 Android arm64 构建。
- 发布预演（`.github/workflows/release.yml`）：Actions 页手动运行 `release`，或推送 `v*` tag。预演构建 Android Release APK 与 iOS 模拟器 Release 包并写校验和；只有 tag 才创建 GitHub Release。Android 配齐 `ANDROID_KEYSTORE_BASE64` / `ANDROID_KEYSTORE_PASSWORD` / `ANDROID_KEY_ALIAS` / `ANDROID_KEY_PASSWORD` Secrets 时使用正式签名，未配置时回退 debug keystore 签名（可直接安装，重跑或切换签名覆盖升级需先卸载旧包）。

## 仓库结构

```
ZhuYe-Mobile/
├── crates/
│   ├── zhuye-mobile-core/   协议镜像、配对、存储、运行时、HTTP/WS 客户端、事件归约、ops、mock_sidecar 示例
│   └── zhuye-mobile-app/    GPUI 界面（设备 / 会话 / 工作区 / 终端）、iOS/Android 入口、macOS 开发预览（不发布）
├── platform/
│   ├── ios/                 Swift 宿主、桥接头、Info.plist、启动图、图标、XcodeGen project.yml
│   └── android/gradle/      Gradle 工程、清单、主题、图标、emoji 字体
├── scripts/                 bootstrap-env.sh / build-ios.sh / build-android.sh / run-macos.sh / check.sh / env.sh
├── docs/architecture.md     架构与实现说明
├── AGENTS.md                开发指南（改代码前必读）
└── .github/workflows/{ci,release}.yml  持续集成与发布预演
```

## 已知限制

- 不实现 PWA 的语音输入与浏览器二维码分享；扫码配对未做（粘贴链接 / 手动输入 / `zhuye://` 深链）。
- Token 存在应用私有目录的 `peers.json`（受系统沙箱保护），未进 Keychain / Keystore。
- iOS 进入后台会被挂起、WebSocket 断开；回到前台自动重连并重拉快照。
- 不做 AAB、iOS 发布签名、生物锁、待审批推送通知；界面仅中文。
- 真机 arm64 是主要目标；Android 模拟器（arm64-v8a / x86_64）用于调试，gpui-mobile 对其支持有限（已知 issue：Vulkan→GLES 回退、Activity 重建 panic，
  清单已用 `configChanges` 规避重建）。

## 许可

Apache-2.0，见 [LICENSE](LICENSE)；第三方来源与许可见 [NOTICE](NOTICE)。
