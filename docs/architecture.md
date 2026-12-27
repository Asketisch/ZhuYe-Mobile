# 架构与实现说明

本文面向维护者，说明 ZhuYe-Mobile 的分层、线程模型、关键流程与平台宿主。开发约定与红线见 [AGENTS.md](../AGENTS.md)。

## 1. 总览

```
┌──────────────────────────── 手机（iOS / Android） ────────────────────────────┐
│  zhuye-mobile-app（GPUI + gpui-kit）                                          │
│    ui/shell 导航壳 ─ ui/peers 设备 ─ ui/session 会话/审批 ─ ui/workspace 文件/Git │
│    ui/terminal 终端（alacritty_terminal + 自绘网格）                            │
│    state/：AppState（运行时、设备清单、能力缓存）  nav（路由与导航事件）           │
│         │  RuntimeHandle::spawn（oneshot）          ▲ channel（事件回流）       │
│  zhuye-mobile-core（零 GUI）                                                   │
│    pairing / peer_store / http(PeerClient) / ws{session,pty} / ops / reducer   │
│    protocol：与桌面端一致的 DTO 镜像                                            │
│         │ tokio 运行时（独立后台线程）                                          │
└─────────┼─────────────────────────────────────────────────────────────────────┘
          │ tailnet（Tailscale App 的 WireGuard 隧道）
┌─────────▼──────────────────── 桌面端 ─────────────────────────────────────────┐
│ zhuye-remote-host :4732（remote-connect 扩展）                                 │
│   /status  /mobile/api/*  /v1/workspaces /v1/sessions  /v1/fs/* /v1/search    │
│   /v1/git/*  WS /v1/ws/session  WS /v1/ws/pty                                 │
│         └──IPC──▶ ZhuYe-Desktop（agent 引擎、工作区、PTY、归档）                 │
└───────────────────────────────────────────────────────────────────────────────┘
```

## 2. 核心 crate：`zhuye-mobile-core`

| 模块 | 职责 | 关键点 |
|---|---|---|
| `pairing` | 解析粘贴的配对链接 / 裸地址 | 支持 `http(s)://host:port/mobile?token=…`、`host:port`、`https://host.ts.net/`；规则对齐上游 `p2p/probe.rs#normalize_manual_base_url`；产出 `PeerConfig{id,label,base_url,token}` |
| `peer_store` | `peers.json` 持久化 | 原子写（临时文件 + rename），`upsert` / `remove` |
| `runtime` | 常驻 tokio 运行时 | 独立线程；`spawn(f) -> oneshot::Receiver`，调用方可在 GPUI 执行器里 `.await`，**不在 GPUI 线程 block_on** |
| `http` | `PeerClient` | `/status`、`/mobile/api/bootstrap`、`/mobile/api/live-sessions`、`/v1/workspaces`、`/v1/sessions`、`/mobile/api/sessions/{id}/snapshot`、`/v1/fs/*`、`/v1/search`、`/v1/git/*`（全部 POST） |
| `error` | `MobileError` | 按状态码 + `{"error"}` 文本归类成中文提示（401 需口令、403 网段/账号/共享/只读、404 mobile 端点未开、超时……）；`Display` 即用户可见文案 |
| `ws::session` | 会话 WebSocket | `/v1/ws/session?workspace=&session_id=&live=1`；首两帧（plugins 事件 + `SessionConfigured`）；新建会话首连不带 `session_id`，收到 `SessionConfigured` 后记住 id，重连时带上，避免桌面端再开一个空会话；`WireEvent` 容错解码；`Submission` 发送；流任务自行指数退避重连（800ms·2ⁿ，上限 10s），回前台由界面 `refresh()` 补拉快照。`slot=remote` 的只读会话只拉快照，不连会话流 |
| `ws::pty` | 终端 WebSocket | `/v1/ws/pty?workspace=`；`WsPtyFrame` 双向帧（`output`/`exit`/`error` ↔ `input`/`resize`）；PTY 不可恢复，断开由界面决定是否重开 |
| `ops` | `Submission` 构造 | `user_input`、`steer`、`interrupt`、`compact`、`rename_session`、`set_permission_mode`、`approval`（工具/Hook）、`plan_approval`、`ask_user_question_response`、`ask_user_input_response`、`mcp_elicitation_response` —— 与 PWA 发送的 Op 一一对应 |
| `reducer` | 事件归约 | 快照 `records` + `in_flight_preview` 初始化，经 `SnapshotSync` 缓冲/重放实时 `Event`：`ChatItem` 列表、`pending: Vec<PendingCard>`、`running` / `permission_mode` / `title`；对齐 PWA `app.js#handleEvent`、`renderSnapshotRecords`、`renderPendingDock` |
| `protocol` | DTO 镜像 | `StatusInfo`、`BootstrapInfo`、`LiveSessionSummary`、`SessionSnapshot`、`InFlightPreview`、`WsPtyFrame`、`SharedWorkspaceEntry`、`TailscaleTrustMode`、`DirListing`/`FsEntry`、`FileContent`、`FileSearchResult`、`GitStatus`/`GitLogEntry` 等；每处标注来源文件，契约测试用上游真实 JSON 夹具防漂移 |

契约测试与 WS 测试在 `core/src/ws/tests.rs`、`core/src/http_tests.rs` 等 `*_tests.rs` 中，用 tokio + 本地监听端口起一个
最小模拟服务端，覆盖握手、首两帧、容错事件、重连退避与错误映射。

### 模拟服务端 `examples/mock_sidecar`

把桌面端与本应用相关的全部路由和两条 WS 做成确定性数据：`/mock/project` 工作区（文件、搜索、Git 状态/差异/日志、
`fs_read`/`fs_write` 内存态存储）、前台会话 `11111111-…`（三类挂起交互，可用 `MOCK_PENDING` 过滤）、PTY 假 shell
（行缓冲、回显、备用屏全屏程序、`ls`/`git status` 等固定输出）。它既是端到端测试夹具，也是 README 里
`scripts/run-macos.sh --mock` 的数据源。

## 3. 应用 crate：`zhuye-mobile-app`

### 启动流程（`app.rs`）

三平台共用 `open_main_window(cx)`：`gpui_kit::init(cx)` → `theme::apply_theme(cx)`（Warm Graphite 暗色 + 平台真实等宽字体探测）→ `platform::apply_system_chrome(cx)` → `cx.open_window(window_options(), Root::new(AppShell))`（`AppShell::try_start` 在建立网络运行时后调用 `platform::install_http_client(runtime, cx)` 安装默认禁用第三方远程图片加载的 `HttpClient` 适配器），
返回的 `Task` 交给 `cx.spawn(...).detach()` 等结果（丢弃会取消开窗）。

| 平台 | 入口 | 备注 |
|---|---|---|
| Android | `platform/android.rs` 的 `android_main` | `android_logger` → `jni::install_panic_hook` → `jni::init_platform(&app)` → `Application::with_platform(shared.into_rc()).with_assets(...).run(open_main_window)`；`run` 阻塞整个生命周期 |
| iOS | `platform/ios.rs` 的 `zhuye_ios_register_app` / `zhuye_ios_run` | 传给 `set_app_callback_with_assets`，由宿主 `platform/ios/App.swift` 调用 |
| macOS | `bin/preview.rs` | 开发 / 测试专用（**非发布平台**）：`gpui_kit::application()` 开手机尺寸窗口（412×892），stderr 日志；支持验证种子环境变量 |

### 平台差异（`platform/`）

- `IS_MOBILE`：回车是换行还是发送、是否弹软键盘等交互细节。
- `data_dir()`：iOS/Android 用 `gpui_mobile::packages::path_provider::support_directory()/zhuye-mobile`；
  非移动端预览在 macOS 用 `~/Library/Application Support/ZhuYe-Mobile`，在 Linux 用 `~/.local/share/ZhuYe-Mobile`。
- `safe_area()`：iOS 由 UIKit 约束处理（返回 0）；Android 读取 `GpuiActivity` 上报的 insets；桌面为 0。每次布局重新读取。
- `init_deep_links()` / `take_pending_link()`：`zhuye://add?url=<编码后的配对链接>`，平台回调可能来自任意线程，只放进互斥槽，
  由界面线程定时取走（GPUI 的 `AsyncApp` 基于 `Rc`，不能跨线程）。
- `scan.rs`：`start_qr_scan()` / `take_pending_scan()` / `parse_scanned_pairing()`，延续跨线程收件箱模式，支撑相机扫码配对。
- `token_store.rs`：iOS Keychain / Android Keystore（AES-256-GCM）口令存储门面；移动端保存与迁移均禁止将明文口令写回 `peers.json`（保存失败直接报错；启动部分迁移失败时落盘副本统一剥离明文，失败条目仅保留本次内存并告警，全部失败则保留原盘文件等待下次重试）。
- `assets()`：组合默认 Lucide 图标集与额外嵌入的 `ScanQrCode` 图标。
- `install_http_client`、`show_keyboard` / `hide_keyboard`、`apply_system_chrome`、剪贴板复制等。

### 主题与设计系统（`theme.rs`）

- 对齐 `ZhuYe-Desktop` 的 Warm Graphite 暗色色板（`#1a1a1a` 画布、`#232322` 顶栏、`#242423` 卡片、`#151514` 凹陷终端/代码底、`#e8b46b` 暖琥珀强调色）与布局/圆角常量。
- 通过哨兵字体比较在各平台探测真实已安装的等宽字体（Android 探测 `Roboto Mono` / `Droid Sans Mono`，iOS/macOS 探测 `Menlo` / `SF Mono`），避免 Android 回退到比例字体 `Roboto`。

### 界面结构（`ui/`）

- `shell/`：屏幕栈 + 条件顶栏（`Chat`/`Terminal`/`File` 自带一体式单层顶栏）+ 悬浮胶囊轻提示 + 深链与扫码结果分发（`mod.rs`、`screen.rs`、`toast.rs`、`guards.rs`、`guards_tests.rs`、`seed.rs`、`tests.rs`）。只有栈顶屏幕渲染；被盖住的屏幕实体仍存活（例如从会话页触发深链打开添加设备页时原会话流保留在栈中）。当前只有设备详情页会进入会话或终端，同一时刻最多存活 1 个会话流或终端流。
  屏幕不互相持有，发 `Nav` 事件给壳，由壳构造下一屏；回到前台时立即排空深链与扫码收件箱。
- `widgets.rs`：统一顶栏容器、卡片、分组卡片与 1px 分隔线、凹陷代码容器、状态圆点、圆角图标磁贴、胶囊标签、紧凑空状态与错误/加载态；`diff.rs` 负责 porcelain 代码 → 色调映射与 git diff 头解析。
- `peers/`：`peers_view`（设备卡片、在线状态点、空态扫码引导卡）、`add_peer`（扫码/粘贴自动解析、自动探测、保留/清除旧口令、保存）、`add_peer_cards`（扫码主卡、表单行、草稿摘要与探测报告卡）与 `add_peer_dialogs`。
- `session/peer_detail/`：设备摘要卡（右上角集成刷新）、工作区胶囊、4 等分快捷工具磁贴 + 新建会话、`sessions.rs` 分组实时/历史会话列表；`401` 时提供「更新口令 / 重新扫码」直达入口。
- `session/chat_view.rs` + `chat_stream.rs` + `composer.rs` + `chat_items.rs`：一体式顶栏、虚拟化聊天列表（全宽 markdown + 底部弱化复制、暖暗用户气泡、克制思考块、单行工具卡片）、横滑轻量操作条、胶囊输入区与圆形琥珀发送按钮（移动端回车换行 + 发送；桌面预览 Ctrl/⌘+Enter）。
- `session/pending_dock/`：底部待处理卡（`mod.rs` 3px 语义色条抬升卡、`parts.rs` 公共部件、`question.rs` 原生单选/多选触控行与自定义补充，`ask.rs` 自由文本），
  dock 高度上限为视口一半，卡片可滚动；提交即发对应 Op，卡片先标记「已回复」等待桌面端 `interaction_resolved` 到达后移除，避免重复提交。
- `workspace/files_view.rs` / `file_view.rs` / `search_view.rs` / `git/{mod,rows}.rs`：等宽路径条与分组文件列表（按扩展名着色）、一体式文件预览/编辑页、胶囊搜索页、分组 Git 状态（已暂存 / 未暂存）与凹陷 Diff 面板。
- `terminal/`：`vt.rs`（`alacritty_terminal::Term` 封装 + `display_offset`）、`palette.rs`（Warm Graphite 定制 ANSI 16 色与 256 色解析）、`term_render.rs`（动态字号度量、`collect_rows`、琥珀反显块状光标）、`term_screen.rs`（一体式顶栏、缩放 `A-/A+`、点击聚焦、浮层回底胶囊）、`term_view.rs`（连接/重连/缩放/输入/按键）、`input_bar.rs`（单行横滑实体键帽条 + 胶囊命令输入）。

### 事件与响应式

- 网络结果经 `RuntimeHandle::spawn` 返回的 oneshot 在 GPUI 任务里 `.await`，随后 `cx.notify()` 更新视图。
- 流式数据（WS 事件、PTY 输出）经 channel 送到界面侧任务，再归约进实体状态。
- 终端 VT 状态放在 `Rc<RefCell<Vt>>`，重绘在 `canvas` 的 prepaint/paint 里按网格单元格完成，不构建大量 GPUI 元素。
- 窗口尺寸变化在 prepaint 时按 `term_render::fit` 重新计算 `cols/rows`（下限对齐服务端 10×4，忽略 `<= 0` 的未就绪尺寸），并通知 PTY 发 `Resize`。

## 4. 平台宿主

### iOS（`platform/ios/`）

- `App.swift`：`@main AppDelegate` → `UIWindow` + `MainController`。`viewDidLoad` 中创建 `GPUITextView`：依次
  `gpui_ios_set_embedded()`、注册 `CredentialStore` 与 `QrScannerLauncher`、`zhuye_ios_register_app()`、`zhuye_ios_run()`、`gpui_ios_get_window()`、`gpui_ios_view_controller(window)`，
  把 GPUI 的控制器挂为子控制器。视图约束：上贴 `safeAreaLayoutGuide.top`，下贴 `keyboardLayoutGuide.top`，左右贴边。
- `QrScanner.swift`：`AVFoundation` + `UIKit` 全屏原生二维码扫描控制器（支持权限申请、无摄像头降级、手电筒、震动反馈、防重入单次回调）。
- `CredentialStore.swift`：`Security.framework` Keychain 口令存储（`kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly`）。
- 帧驱动：`CADisplayLink`（`preferredFrameRateRange` 取屏幕最大帧率）；`gpui_ios_request_frame` 返回 `false` 时暂停，
  `gpui_ios_set_frame_waker` 的回调恢复。`layoutSubviews` 在禁用动画的事务里同步 frame 并调用 `gpui_ios_layout_view`。
- 生命周期：`applicationDidBecomeActive` / `WillResignActive` / `WillEnterForeground` / `DidEnterBackground` / `WillTerminate`
  转发到 `gpui_ios_*`；`openURL` 转发 `gpui_ios_handle_open_url` 供 deeplink 包分发。
- `Embedding.h` 是 Swift 桥接头，引入 `gpui_ios.h` 并声明本应用的 `zhuye_ios_*` 注册与回调接口。
- `project.yml`（XcodeGen）：静态链接 `target/<ZHUYE_RUST_TARGET>/<debug|release>/libzhuye_mobile_app.a`
  （`-force_load` + `-ObjC` + 框架列表，关闭 `ENABLE_DEBUG_DYLIB`、`DEAD_CODE_STRIPPING`），`ARCHS`/`VALID_ARCHS` 由
  `ZHUYE_ARCHS` 注入，生成共享 scheme `ZhuYeMobile`。
- `Info.plist`：ATS 当前保留 `NSAllowsArbitraryLoads`（不并设会导致其失效的 `NSAllowsLocalNetworking`；全仓 Swift/Rust 零处调用 `URLSession`/`CFNetwork`/`WKWebView`，业务 HTTP/WS 均走 `reqwest`/`tokio-tungstenite`/`rustls-tls-webpki-roots` 不经 ATS，GPUI 远程图片亦已禁用，公网明文提醒由 `EndpointSecurity` 分级负责；待具备 iOS 真机验证条件后再评估移除该键）、`NSLocalNetworkUsageDescription`、`NSCameraUsageDescription`、`CADisableMinimumFrameDurationOnPhone`、
  `UIRequiresFullScreen`、`zhuye` URL scheme、竖屏 + 左右横屏。

### Android（`platform/android/gradle/`）

- 清单：`dev.gpui.mobile.GpuiActivity`（gpui-mobile 的 NativeActivity 子类，含 IME 合成），`android.app.lib_name=${nativeLibraryName}`
  → `zhuye_mobile_app`；`zhuye` scheme 深链；`configChanges` 覆盖旋转/键盘/暗色/字号/语言/方向等（规避 gpui-mobile 重建 Activity panic）；
  `usesCleartextTraffic=true`（理由同上）；`CAMERA` 权限与可选 `uses-feature`，注册独立 `com.asketisch.zhuyemobile.QrScannerActivity`。
- `app/src/main/java/com/asketisch/zhuyemobile/`：
  - `QrScannerActivity.java`：`Camera2` + `com.google.zxing:core:3.5.3`（纯 Java 离线解码，兼容无 GMS 机型），支持运行时权限、手电筒与反色二维码识别。
  - `TokenStore.java`：`AndroidKeyStore`（AES-256-GCM）加解密口令并存入 `MODE_PRIVATE` `SharedPreferences`。
- `app/build.gradle.kts`：AGP 9.1.0（需 `build-tools;36.0.0`），compileSdk/targetSdk 34，minSdk 26，Java 17；`java.srcDirs` 包含本应用 `src/main/java` 以及
  `-PGPUI_MOBILE_SRC` 下的 `android/java` 与已启用包（clipboard、deeplink）的 Java 胶水；`-Pzhuye.abis` 决定 `abiFilters`
  与 jniLibs 保留调试符号列表；依赖 `androidx.core`、`core-splashscreen` 与 `com.google.zxing:core:3.5.3`。资产 `assets/fonts/NotoColorEmoji.ttf`（CBDT）
  供 gpui-mobile 在 Android 13+ 上提供可渲染的 emoji，`OFL.txt` 随附。
- 构建链：`cargo ndk -t <abi> --platform 26 -o app/src/main/jniLibs build -p zhuye-mobile-app --lib [--release]`
  → `./gradlew assembleDebug|Release`。

## 5. 线程模型

- **主线程**：GPUI 事件循环（iOS 为 UIKit runloop + CADisplayLink；Android 为 `android_main` 驱动的原生事件循环；桌面为 GPUI 自己的循环）。
  所有界面状态、实体、`Rc<RefCell<…>>` 都在主线程。
- **tokio 线程（`RuntimeHandle`）**：HTTP 请求、WS 连接与读写、重连计时、PTY 帧收发。结果经 oneshot / channel 回到主线程。
- **gpui-mobile 原生线程**：Android 的系统回调（JNI）由 gpui-mobile 自己派发到主线程；iOS 全在主线程。
- 阻塞约束：主线程上不做 `block_on`、不做大文件解析（文件/搜索/Git 文本都在 tokio 任务或后台任务里处理）。

## 6. 协议备忘（对齐上游 remote-host）

- 基础地址来自 `PeerConfig.base_url`（不含 `/mobile` 后缀）；原生 HTTP 与 WS 握手均通过 `Authorization: Bearer <token>` 请求头携带口令，避免进入 URL/日志（服务端仍兼容 `?token=` 与 Cookie 给浏览器 PWA）。
- `/v1/ws/session` 首两帧、`Event` 与 `Submission` 的 JSON 形态由 `zhuye_protocol` 定义；`WireEvent` 对未知事件容错。
- `/v1/git/*` 是 POST + JSON；`/v1/git/status` 的 `status` 是 porcelain 两列裁剪后的代码，上游 `diff_stat` 通过 `git diff --numstat -z` 填充 `added/removed`，移动端在两者任一 `> 0` 时展示 `+N −M`；
  `/v1/git/working-diff` 返回整段 diff 文本（含 untracked，按 `diff --git a/X b/X` 头切分到文件）。
- `/v1/fs/list` 默认深度 4 且扁平；本端与 PWA 一致请求 `max_depth: 1`，用 `DirListing::direct_children()` 过滤当前层。
- `/v1/fs/write {workspace, path, content}`；文件内容被截断或为二进制时界面只读。
- `/v1/search` 返回 `FileSearchResult{root, query, hits[{path, line, context}], truncated}`；本端请求上限 200，界面最多显示 200。
- 终端帧为 `WsPtyFrame`（定义在 `core/src/protocol/pty.rs`）：`input` / `output` 的 `data_b64` 字段均使用标准 Base64 编码字节。

## 7. 测试与验证策略

| 层次 | 位置 | 方式 |
|---|---|---|
| 核心单测 | `core/src/*_tests.rs`、`protocol/*_tests.rs`、`reducer/*_tests.rs`、`reducer/chat_model/tests.rs` | 纯函数、归约边界、DTO 契约（上游真实 JSON 夹具） |
| WS 测试 | `core/src/ws/{tests,auth_tests,bind_tests,limits_tests,util_tests}.rs` | 本地监听端口 + 模拟服务端：首两帧、容错事件、积压排空、提交、重连退避、脱敏 |
| 界面逻辑单测 | `app/src/ui/widgets_tests.rs`、`ui/shell/{tests,guards_tests}.rs`、`ui/session/{chat_stream_tests,peer_detail/tests}.rs`、`workspace/diff_tests.rs`、`terminal/{vt_tests,term_render_tests,term_view_tests}.rs`、`state/app_state_tests.rs`、`platform/tests.rs` | 状态映射、返回键决策、重入守卫、密钥库顺序与回滚、diff 解析、VT 行为与控制字符过滤、深链解析 |
| 端到端（本机） | `scripts/run-macos.sh --mock` + 验证种子 + 截图/AX/真实点击 | 已覆盖：设备、实时/历史会话、流式、审批/问题/提问卡片、重命名/压缩/中断/引导/权限模式、文件编辑保存、搜索、Git 暂存/提交、终端渲染/输入/快捷键 |
| 交叉编译 | `cargo build -p zhuye-mobile-app --lib --target <triple>` | iOS 真机 / 模拟器三元组与 Android ABI |
| 宿主构建 | `scripts/build-ios.sh --simulator --no-run`、`scripts/build-android.sh --no-run` | 需 Xcode / Android SDK（见 README） |

## 8. 演进注意

- 升级 gpui-mobile / gpui-kit / zhuye-protocol 时要整体验证：iOS 宿主头文件与 FFI 名称、Android Java 胶水路径
  （`src/android/java` 与 `src/packages/<name>/java`）、`gpui_ios_*` 导出列表、GPUI API 变化。
- 新增 gpui-mobile package 时，除在根 `Cargo.toml` 启用特性外，还要把对应 `packages/<name>/java` 加进 Android 的 `java.srcDirs`。
- 全仓测试统一放在 `*_tests.rs`（或模块目录下的 `tests.rs`），通过 `#[cfg(test)] #[path = "..."] mod tests;` 引入，禁止内联 `mod tests {`。
- 新增平台能力优先放在 `platform/`，界面层不直接引用 `gpui_mobile`（仅限 `platform/{android,ios,mod}.rs`）。
