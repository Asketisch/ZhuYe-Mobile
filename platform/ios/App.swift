// ZhuYe Mobile 的 iOS 宿主：用 UIKit 托管 gpui-mobile 渲染的嵌入式视图。
//
// 启动顺序（与 gpui-mobile 示例工程的嵌入模式一致）：
//   1. 视图控制器加载时调用 gpui_ios_set_embedded()，声明几何尺寸由 UIKit 决定；
//   2. zhuye_ios_register_app() 登记 Rust 侧的启动回调（开窗、建根视图）；
//   3. zhuye_ios_run() 启动 GPUI 运行循环并立即返回；
//   4. 取出 GPUI 的 UIViewController，作为子控制器挂到本视图上。
//
// 布局：GPUI 视图贴合安全区上沿与键盘布局辅助线之间，由 UIKit 处理刘海、Home 指示条与软键盘。
// 帧驱动：CADisplayLink 默认按屏幕刷新率触发；GPUI 没有绘制需求时暂停，由帧唤醒回调恢复。

import UIKit

/// 与 Android 主题及 Warm Graphite 画布底色一致（#1A1A1A），首帧绘制前与系统区域不留缝。
private let surfaceColor = UIColor(red: 26.0 / 255.0, green: 26.0 / 255.0, blue: 26.0 / 255.0, alpha: 1.0)

@main
final class AppDelegate: UIResponder, UIApplicationDelegate {
    var window: UIWindow?

    func application(
        _ application: UIApplication,
        didFinishLaunchingWithOptions launchOptions: [UIApplication.LaunchOptionsKey: Any]?
    ) -> Bool {
        let window = UIWindow(frame: UIScreen.main.bounds)
        window.backgroundColor = surfaceColor
        window.rootViewController = MainController()
        window.makeKeyAndVisible()
        self.window = window
        return true
    }

    func applicationDidBecomeActive(_ application: UIApplication) {
        gpui_ios_did_become_active(nil)
    }

    func applicationWillResignActive(_ application: UIApplication) {
        gpui_ios_will_resign_active(nil)
    }

    func applicationWillEnterForeground(_ application: UIApplication) {
        gpui_ios_will_enter_foreground(nil)
    }

    func applicationDidEnterBackground(_ application: UIApplication) {
        gpui_ios_did_enter_background(nil)
    }

    func applicationWillTerminate(_ application: UIApplication) {
        gpui_ios_will_terminate(nil)
    }

    /// 深链：`zhuye://add?url=…`，交给 gpui-mobile 的 deeplink 包分发给 Rust 侧。
    func application(
        _ app: UIApplication,
        open url: URL,
        options: [UIApplication.OpenURLOptionsKey: Any] = [:]
    ) -> Bool {
        let string = url.absoluteString as NSString
        withExtendedLifetime(string) {
            gpui_ios_handle_open_url(Unmanaged.passUnretained(string).toOpaque())
        }
        return true
    }
}

/// 持有控制器弱引用的 C 回调上下文盒子，避免向 `gpui_ios_set_frame_waker` 传入裸 `passUnretained(self)`。
private final class FrameWakerBox {
    weak var controller: MainController?

    init(_ controller: MainController) {
        self.controller = controller
    }
}

/// 承载 GPUI 内容的嵌入视图：UIKit 决定它的位置与大小，GPUI 只在里面绘制。
final class GPUITextView: UIView {
    private let gpuiWindow: UnsafeMutableRawPointer
    private var frameWakerBox: Unmanaged<FrameWakerBox>?
    let contentController: UIViewController

    override init(frame: CGRect) {
        gpui_ios_set_embedded()
        CredentialStore.register()
        zhuye_ios_register_qr_launcher {
            DispatchQueue.main.async {
                QrScannerLauncher.present()
            }
        }
        zhuye_ios_register_app()
        zhuye_ios_run()
        guard let window = gpui_ios_get_window(),
              let controller = gpui_ios_view_controller(window) else {
            fatalError("无法创建 GPUI 视图")
        }
        gpuiWindow = window
        contentController = Unmanaged<UIViewController>.fromOpaque(controller).takeUnretainedValue()
        super.init(frame: frame)
        clipsToBounds = true
        backgroundColor = surfaceColor
    }

    required init?(coder: NSCoder) { fatalError("init(coder:) 不受支持") }

    deinit {
        clearFrameWaker()
    }

    func attach(to parent: UIViewController) {
        parent.addChild(contentController)
        addSubview(contentController.view)
        contentController.didMove(toParent: parent)
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        guard bounds.width > 0, bounds.height > 0,
              contentController.view.frame != bounds else { return }
        // 几何变化与重绘放在同一事务里：否则 Core Animation 会把上一帧拉伸到下一帧，文字和控件会短暂变形。
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        contentController.view.frame = bounds
        gpui_ios_layout_view(gpuiWindow)
        _ = drawFrame()
        CATransaction.commit()
    }

    /// 向 GPUI 要一帧；返回是否还需要下一帧。
    @discardableResult
    func drawFrame() -> Bool { gpui_ios_request_frame(gpuiWindow) }

    /// 登记帧唤醒回调：GPUI 主动要帧时唤醒 `controller` 的显示链（非主线程时切回主队列）。
    func setFrameWaker(for controller: MainController) {
        clearFrameWaker()
        let box = Unmanaged.passRetained(FrameWakerBox(controller))
        frameWakerBox = box
        gpui_ios_set_frame_waker(gpuiWindow, { context in
            guard let context = context else { return }
            let box = Unmanaged<FrameWakerBox>.fromOpaque(context).takeUnretainedValue()
            let resume: () -> Void = { [weak box] in
                box?.controller?.resumeDisplayLink()
            }
            if Thread.isMainThread {
                resume()
            } else {
                DispatchQueue.main.async(execute: resume)
            }
        }, box.toOpaque())
    }

    /// 清除帧唤醒回调并释放上下文盒子，可重复调用。
    func clearFrameWaker() {
        gpui_ios_set_frame_waker(gpuiWindow, nil, nil)
        frameWakerBox?.release()
        frameWakerBox = nil
    }
}

/// 根视图控制器：铺开 GPUI 视图，并用 CADisplayLink 驱动帧。
final class MainController: UIViewController {
    private var gpuiView: GPUITextView!
    private var displayLink: CADisplayLink?

    deinit {
        gpuiView?.clearFrameWaker()
    }

    fileprivate func resumeDisplayLink() {
        displayLink?.isPaused = false
    }

    override func viewDidLoad() {
        super.viewDidLoad()
        overrideUserInterfaceStyle = .dark
        view.backgroundColor = surfaceColor

        gpuiView = GPUITextView(frame: .zero)
        gpuiView.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(gpuiView)
        gpuiView.attach(to: self)

        NSLayoutConstraint.activate([
            gpuiView.topAnchor.constraint(equalTo: view.safeAreaLayoutGuide.topAnchor),
            gpuiView.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            gpuiView.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            gpuiView.bottomAnchor.constraint(equalTo: view.keyboardLayoutGuide.topAnchor),
        ])
    }

    override var preferredStatusBarStyle: UIStatusBarStyle { .lightContent }

    override func viewDidAppear(_ animated: Bool) {
        super.viewDidAppear(animated)
        guard displayLink == nil else { return }
        let link = CADisplayLink(target: self, selector: #selector(onFrame))
        // ProMotion 机型放开到屏幕最大刷新率；需要 Info.plist 里的 CADisableMinimumFrameDurationOnPhone。
        let maxFPS = Float(view.window?.windowScene?.screen.maximumFramesPerSecond ?? 120)
        link.preferredFrameRateRange = CAFrameRateRange(minimum: 60, maximum: maxFPS, preferred: maxFPS)
        link.add(to: .main, forMode: .common)
        displayLink = link
        // 空闲时显示链会暂停，由 GPUI 的帧唤醒回调重新启动。
        gpuiView.setFrameWaker(for: self)
    }

    override func viewWillDisappear(_ animated: Bool) {
        gpuiView?.clearFrameWaker()
        displayLink?.invalidate()
        displayLink = nil
        super.viewWillDisappear(animated)
    }

    @objc private func onFrame() {
        if !gpuiView.drawFrame() {
            displayLink?.isPaused = true
        }
    }
}
