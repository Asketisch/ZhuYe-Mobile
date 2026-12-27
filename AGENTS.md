# 烛夜移动端 ZhuYe-Mobile 开发指南

所有文档都应是规范化的：只保留当前有效状态，不留过时评论。

## 项目概览

ZhuYe-Mobile 是 [ZhuYe-Desktop](../ZhuYe-Desktop) 的 **remote-connect（Tailscale）服务** 的纯 Rust 移动客户端：
用 GPUI（`gpui` 0.3 + `gpui-mobile` 平台层 + `gpui-kit` 组件库）直接渲染原生界面，支持 **iOS 与 Android**，
功能对齐桌面端内嵌的移动端 PWA（`remote-connect` 扩展的 `zhuye-remote-host` 在 `:4732` 上提供的 HTTP + WebSocket 服务）。

**发布平台只有 iOS 与 Android。** macOS 仅作开发 / 测试载体（`bin/preview.rs` 手机尺寸预览窗口 + `cargo test`），
不打包、不发布 macOS 版本；`platform/` 下不允许出现新的发布目标。

**手机只做控制与展示**：不跑模型、不跑 agent、不做任何推理；所有会话、文件、终端操作都发往桌面端的
`zhuye-remote-host`，由桌面端执行。

| 层 | 位置 | 职责 |
|---|---|---|
| 核心逻辑（零 GUI） | `crates/zhuye-mobile-core/` | 配对链接解析、设备清单存储 `peers.json`、tokio 运行时、`PeerClient` HTTP 封装、WS 会话流/终端流、`Submission` 构造、事件归约（`WireEvent`/快照 → 聊天模型）、与桌面端一致的线格式 DTO 镜像；附 `examples/mock_sidecar` 模拟服务端 |
| 应用层（GPUI） | `crates/zhuye-mobile-app/` | `app.rs` 共用启动流程；`platform/` 平台入口与差异（数据目录、安全区、键盘、剪贴板、深链、系统栏）；`state/` 设备清单与导航；`ui/` 全部屏幕（设备、会话、工作区、终端）；`bin/preview.rs` macOS 开发预览（不发布） |
| iOS 宿主 | `platform/ios/` | UIKit 托管 gpui-mobile 嵌入式视图的 Swift 宿主（`App.swift`）、`Embedding.h`/`gpui_ios.h`、`Info.plist`、`LaunchScreen.storyboard`、图标、XcodeGen `project.yml` |
| Android 宿主 | `platform/android/gradle/` | Gradle 工程（AGP 9.1.0 + Gradle 9.9.2）：`dev.gpui.mobile.GpuiActivity` 托管 NativeActivity，gpui-mobile Java 胶水源码直接引用 gpui-mobile 源码目录；清单、主题、图标、`NotoColorEmoji.ttf` |
| 脚本与 CI | `scripts/` · `.github/workflows/{ci,release}.yml` | `env.sh` 共用工具、`bootstrap-env.sh` 环境准备、`build-ios.sh`、`build-android.sh`、`run-macos.sh`、`check.sh` |

## 红线（改任何代码前必读）

1. **不修改上游仓库** `/Users/demon/Code/ZhuYe-Desktop`、`/Users/demon/Code/ZhuYe-Plugins`。协议 DTO 以只读方式镜像进 `core/src/protocol/`，
   并在注释标注来源；行为以桌面端 `remote-host` 与内嵌 PWA（`crates/remote-host/src/server/web/*.js`）为准。
2. **绝不关闭 TLS 证书校验**。HTTPS / WSS 一律走 `rustls-tls-webpki-roots`（iOS 上 native-roots 不可用）。
   `usesCleartextTraffic` / `NSAllowsArbitraryLoads` 只针对桌面端 remote-connect 的明文 HTTP/WS（流量由 Tailscale 隧道或回环承载）。
3. **`zhuye-mobile-core` 零 GUI 依赖**，可在宿主机直接 `cargo test`。所有网络 I/O 都在 `runtime::RuntimeHandle` 的独立
   tokio 线程上，界面层不得 `block_on`（用 `cx.spawn` / `cx.background_spawn` 等结果）。
4. **版本钉死**：`gpui-mobile`、`gpui-kit`、`zhuye-protocol` 都以 `rev` 钉住，升级是显式动作，须整体验证三平台。
   `gpui = "=0.3.0"` 与 `gpui-kit` 的 `gpui-pre` 特性组合与 gpui-mobile 示例 CI 一致，不要混用 `gpui-fast`。
5. **代码规范**（与 ZhuYe-Desktop 对齐）：中文注释；每个 `.rs` ≤ 500 行（超了就拆目录）；`warnings = deny`、
   `clippy::all = deny`（宽松清单见根 `Cargo.toml` 的 `[workspace.lints.clippy]`）；测试放在 `*_tests.rs`，
   用 `#[cfg(test)] #[path = "…_tests.rs"] mod tests;` 引入；用户可见的错误信息一律中文。
6. **App 标识** `com.asketisch.zhuyemobile`（桌面端为 `com.asketisch.zhuyedesktop`）；应用名 `ZhuYe Mobile`。
7. 未经用户要求**不要 commit / push**。

## 常用命令

```bash
# 提交前检查：fmt + clippy（--workspace --all-targets）+ 全部单测
scripts/check.sh

# 本机预览（与移动端同一份界面代码）＋ 内置模拟服务端（127.0.0.1:4733）
scripts/run-macos.sh --mock
#   常带种子环境变量直达某屏，见下文「验证种子」

# 只跑模拟服务端（供移动端/预览连接）
cargo run -p zhuye-mobile-core --example mock_sidecar -- --port 4733

# 工具准备（无需 sudo，装到 ~/.zhuye-mobile-tools 与 ~/Library/Android/sdk）
scripts/bootstrap-env.sh
# 构建 Android APK 并安装启动（--emulator 自动匹配模拟器 ABI；--no-run 只构建）
scripts/build-android.sh --emulator --screenshot /tmp/android.png
# 构建 iOS（模拟器无需签名；真机需 Xcode 团队，或 DEVELOPMENT_TEAM=XXXXXXXXXX）
scripts/build-ios.sh --simulator --screenshot /tmp/ios.png
# 发布预演：GitHub Actions 手动运行 release，或推送 v* tag（见 .github/workflows/release.yml）
```

## 验证种子（macOS 预览与自动化截图）

定义在 `crates/zhuye-mobile-app/src/platform/mod.rs`（仅非移动端生效）：

| 环境变量 | 作用 |
|---|---|
| `ZHUYE_MOBILE_PEER` | 配对链接/裸地址；启动时写入设备清单（同地址旧记录被更新） |
| `ZHUYE_MOBILE_OPEN` | 启动后直达：`peer` / `chat:<会话 id>` / `files[:<路径>]` / `file:<路径>` / `search` / `git` / `terminal` |
| `ZHUYE_MOBILE_SEND` | 打开会话后延迟自动发送的消息（验证流式回合） |
| `ZHUYE_MOBILE_SEARCH` | 打开搜索页后自动执行的关键词 |
| `ZHUYE_MOBILE_WORKSPACE` | 工作区路径；配合 mock 默认 `/mock/project` |

`mock_sidecar` 用 `MOCK_PENDING=approval,question,ask` 控制前台会话自带哪些挂起交互（默认三类全有）。

## 协议要点（均已对照上游源码核实）

- 鉴权：`Authorization: Bearer <token>`（原生 HTTP 与 WS 握手均经请求头传递，避免口令进入 URL；服务端仍兼容 `?token=` 与 Cookie 给浏览器 PWA 使用）。默认 `same-user-auto` 信任模式下，同账号
  Tailscale 手机免 token；但通过 `adb reverse` / 回环地址连接真实 `remote-connect` 扩展时同样需要口令
  （`mock_sidecar` 可传 `--token <口令>` 模拟）。握手探测用 `GET /status`（桌面端与插件端已修复非回环 `/v1/identity` 拉取 Tailscale 身份供 WHOIS 鉴权，仍保留 `/status` 作为跨版本探测入口）；
  身份与会话摘要用 `GET /mobile/api/bootstrap`（受桌面端 `enable_mobile_web` 控制，关闭时 404 → 降级为仅历史会话）。
- 会话流：WS `/v1/ws/session?workspace=&session_id=&live=1`；首两帧为 plugins 事件与 `SessionConfigured`；
  新建会话首连不带 `session_id`，客户端在 `SessionConfigured` 后记住 id，重连必须带上，否则桌面端会再开一个空会话。
  `slot=remote`（`readonly`）的实时会话只拉快照，不连会话流。
  快照含 `records_truncated`（超 2000 条或约 8 MiB 时由桌面端裁剪），为真时顶栏提示「仅加载最近 N 条历史记录」，
  且 `SnapshotSync` 改用连续消息锚点（`anchor_tail`）对账本地乐观发送。
  服务端推 `Event`，客户端发 `Submission`（`zhuye_protocol`）；用 `WireEvent` 容错解码未知事件；
  收到 `stream_lagged` / `event_stream_lagged` 时落成提示并按 2s 节流自动重拉快照。
- 终端：WS `/v1/ws/pty?workspace=`；需要 `share_workspaces && allow_remote_write`。收发帧为 `WsPtyFrame`（`input` / `output` 的 `data_b64` 字段为标准 Base64），尺寸变化发 `Resize`。
- 写操作受 `allow_remote_write` 与只读白名单 `is_readonly_op` 约束。
- `/v1/git/*` 全部是 **POST + JSON body**；`/v1/git/status` 的 `status` 字段是裁剪后的 porcelain 代码
  （`M`/`MM`/`??`/`A`/`D`…）；`/v1/git/working-diff` 桌面端上限 4 MiB 并追加截断尾标，移动端 `MAX_DIFF_BYTES` 留足 8 MiB
  以容纳 JSON 转义与尾标，`diff.rs` 识别尾标后在 Git 页展示提示条；`/v1/fs/list` 默认深度 4 扁平返回，PWA 传 `max_depth: 1`（本端一致）；
  `/v1/search` 默认上限 200、PWA 请求 40 条（本端请求 200，页面最多显示 200）。
- PWA 对齐的行为细节：审批按钮「批准一次 / 本会话允许 / 拒绝」（拒绝原因可填，留空默认「用户在移动端拒绝」）；选择题每题一个
  「自定义补充（可选）」输入框，提交每题一个 `Answer{selected, custom}`，跳过发每题空答案；request id 放在 op 内部；
  终端快捷栏 Ctrl+C `\x03`、Ctrl+D `\x04`、Esc `\x1b`、Tab `\t`、↑ `\x1b[A`、↓ `\x1b[B`、←/→（备用屏下方向键滚动）。
  在 PWA 基础上补了 ←/→、复制（`Vt::visible_text` 取可见区文本写入剪贴板，本地操作不发桌面端）与清屏；快捷键行
  用 `flex_wrap` 换行，窄屏不横向溢出。聊天里助手回复、思考过程、工具参数/输出都有复制按钮。

## 平台层备忘

- **GPUI 0.3.0**：`EventEmitter` 不在 prelude；`overflow_*_scroll` 需 `.id()`；`ScrollEvent`/`on_scroll`（旧 `ScrollWheelEvent` 已弃用）；
  `window.text_system().shape_line(...)` 才可画自绘文本；`Editor` 要 `.size_full()` 才填满容器；`#[derive(Clone)]` 才能被 `cx.spawn` 捕获。
- **alacritty_terminal 0.26 / vte 0.15**：`Term` 实现的是 `vte::ansi::Handler`，用 `Processor::advance` 喂字节；`Term::new` 需要自定义
  `Dimensions`；`grid.display_iter()` 才带 `display_offset`（`grid[Line]` 不带）；`TermMode` 在 `term::TermMode`，`Flags` 在 `term::cell::Flags`。
- **gpui-mobile iOS**：宿主走嵌入式模式（`gpui_ios_set_embedded` → 注册回调 → `run` → 取 `view_controller` 挂为子控制器），
  视图贴合 `safeAreaLayoutGuide.top` 与 `keyboardLayoutGuide.top`；`gpui_ios.h` 逐字复制自其示例工程（见 `platform/ios/NOTICE.md`）。
- **gpui-mobile Android**：`dev.gpui.mobile.GpuiActivity`（NativeActivity 子类）按清单里的 `android.app.lib_name`
  加载 `libzhuye_mobile_app.so`；`android_activity` 的 `native-activity` 特性导出 `ANativeActivity_onCreate` 并调用 `android_main`。
  清单设 `configChanges` 防旋转重建（gpui-mobile issue #121：重建 Activity 会 panic）。emoji 走 APK assets 里的
  `fonts/NotoColorEmoji.ttf`（CBDT，Android 13+ 系统字体是 COLR v1，swash 画不出来；OFL 见同目录 `OFL.txt`）。
- **Linux 上不要 `cargo test --workspace`**：应用 crate 的 `gpui` 依赖在 Linux 需要 X11/Wayland 系统库，CI 的 Linux 任务只做 Android 交叉构建。

## 已知限制（v1）

- PWA 的语音输入与「二维码分享」依赖浏览器能力，原生端不实现（配对方式：相机扫码、粘贴链接、手动输入、`zhuye://add?url=<编码后的配对链接>` 深链）。
- 桌面端默认不开启「二维码包含 Token」，若桌面端使用需要口令的信任模式，请开启后再扫码或手动补填一次；重扫无 token 二维码时本机已保存口令会自动保留。
- 移动端口令存于 iOS Keychain / Android Keystore（AES-256-GCM）；旧版 `peers.json` 明文口令启动时自动迁移。桌面预览仍存于 `0o600` 的 `peers.json`。
- iOS 后台挂起会断 WS，回前台自动重连并重拉快照。
- 未做 AAB、iOS 发布签名、生物锁、待审批推送通知、英文界面。Android `v*` tag 发版要求配置 `ANDROID_KEYSTORE_*` 正式签名，仅手动预检与本地未配置时回退 debug keystore 签名。
- 修复上游 `/v1/identity` 鉴权、网格发现、SSH 主机管理不在本仓库范围。

## 文档索引

| 想了解什么 | 读哪里 |
|---|---|
| 用户向说明（功能、安装、构建） | [README.md](README.md) · [README.en.md](README.en.md) |
| 架构、模块图、数据流、线程模型、测试策略 | [docs/architecture.md](docs/architecture.md) |
| 第三方来源与许可 | [NOTICE](NOTICE) · [platform/ios/NOTICE.md](platform/ios/NOTICE.md) |
| 上游协议参考（只读） | `ZhuYe-Desktop/crates/remote-host/src/server/`、`ZhuYe-Desktop/crates/remote-ipc/src/types_tailscale.rs`、`ZhuYe-Plugins/plugins/remote-connect/` |
