// 原生 QR 码扫描页：仅依赖系统 AVFoundation 与 UIKit，零第三方库。

import AVFoundation
import UIKit

enum QrScannerLauncher {
    static func present() {
        assert(Thread.isMainThread)
        guard let top = topViewController() else {
            notifyError("无法打开扫码界面")
            return
        }
        if top is QrScannerController {
            return
        }
        let scanner = QrScannerController()
        scanner.modalPresentationStyle = .fullScreen
        top.present(scanner, animated: true)
    }

    private static func topViewController() -> UIViewController? {
        let scenes = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
        let activeScene = scenes.first { $0.activationState == .foregroundActive } ?? scenes.first
        let window = activeScene?.windows.first { $0.isKeyWindow } ?? activeScene?.windows.first
        var root = window?.rootViewController
        while let presented = root?.presentedViewController {
            root = presented
        }
        return root
    }

    fileprivate static func notifyCode(_ text: String) {
        text.withCString { zhuye_ios_on_qr_code($0) }
    }

    fileprivate static func notifyError(_ message: String) {
        message.withCString { zhuye_ios_on_qr_error($0) }
    }

    fileprivate static func notifyCancelled() {
        zhuye_ios_on_qr_cancelled()
    }
}

final class QrScannerController: UIViewController, AVCaptureMetadataOutputObjectsDelegate {
    private let session = AVCaptureSession()
    private let sessionQueue = DispatchQueue(label: "com.asketisch.zhuyemobile.qr")
    private var previewLayer: AVCaptureVideoPreviewLayer?
    private var videoDevice: AVCaptureDevice?
    private var sessionConfigured = false
    private let stateLock = NSLock()
    private var _finished = false
    private var finished: Bool {
        get {
            stateLock.lock()
            defer { stateLock.unlock() }
            return _finished
        }
        set {
            stateLock.lock()
            _finished = newValue
            stateLock.unlock()
        }
    }
    private var torchEnabled = false

    private let maskLayer = CAShapeLayer()
    private let frameLayer = CAShapeLayer()
    private let hintLabel = UILabel()
    private let cancelButton = UIButton(type: .system)
    private let torchButton = UIButton(type: .system)

    override var preferredStatusBarStyle: UIStatusBarStyle { .lightContent }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .black
        setupOverlay()
        checkPermissionAndStart()
    }

    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        previewLayer?.frame = view.bounds
        updatePreviewOrientation()
        updateCutoutOverlay()
    }

    override func viewWillDisappear(_ animated: Bool) {
        super.viewWillDisappear(animated)
        stopSession()
    }

    deinit {
        stopSession()
    }

    private func setupOverlay() {
        maskLayer.fillRule = .evenOdd
        maskLayer.fillColor = UIColor.black.withAlphaComponent(0.58).cgColor
        view.layer.addSublayer(maskLayer)

        frameLayer.fillColor = UIColor.clear.cgColor
        frameLayer.strokeColor = UIColor.white.cgColor
        frameLayer.lineWidth = 3.0
        frameLayer.lineCap = .round
        view.layer.addSublayer(frameLayer)

        hintLabel.text = "将桌面端二维码放入框内"
        hintLabel.textColor = .white
        hintLabel.font = .systemFont(ofSize: 15, weight: .medium)
        hintLabel.textAlignment = .center
        hintLabel.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(hintLabel)

        cancelButton.setTitle("取消", for: .normal)
        cancelButton.setTitleColor(.white, for: .normal)
        cancelButton.titleLabel?.font = .systemFont(ofSize: 16, weight: .medium)
        cancelButton.backgroundColor = UIColor.black.withAlphaComponent(0.45)
        cancelButton.layer.cornerRadius = 18
        cancelButton.contentEdgeInsets = UIEdgeInsets(top: 8, left: 16, bottom: 8, right: 16)
        cancelButton.addTarget(self, action: #selector(onCancel), for: .touchUpInside)
        cancelButton.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(cancelButton)

        torchButton.setTitle("手电筒", for: .normal)
        torchButton.setTitleColor(.white, for: .normal)
        torchButton.titleLabel?.font = .systemFont(ofSize: 15, weight: .medium)
        torchButton.backgroundColor = UIColor.black.withAlphaComponent(0.45)
        torchButton.layer.cornerRadius = 18
        torchButton.contentEdgeInsets = UIEdgeInsets(top: 8, left: 14, bottom: 8, right: 14)
        torchButton.addTarget(self, action: #selector(onToggleTorch), for: .touchUpInside)
        torchButton.isHidden = true
        torchButton.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(torchButton)

        NSLayoutConstraint.activate([
            cancelButton.topAnchor.constraint(equalTo: view.safeAreaLayoutGuide.topAnchor, constant: 12),
            cancelButton.leadingAnchor.constraint(equalTo: view.leadingAnchor, constant: 16),

            torchButton.topAnchor.constraint(equalTo: view.safeAreaLayoutGuide.topAnchor, constant: 12),
            torchButton.trailingAnchor.constraint(equalTo: view.trailingAnchor, constant: -16),

            hintLabel.centerXAnchor.constraint(equalTo: view.centerXAnchor),
            hintLabel.bottomAnchor.constraint(equalTo: view.safeAreaLayoutGuide.bottomAnchor, constant: -48),
        ])
    }

    private func updateCutoutOverlay() {
        let bounds = view.bounds
        let side = min(bounds.width, bounds.height) * 0.66
        let rect = CGRect(
            x: (bounds.width - side) / 2.0,
            y: (bounds.height - side) / 2.0 - 16.0,
            width: side,
            height: side
        )

        let fullPath = UIBezierPath(rect: bounds)
        fullPath.append(UIBezierPath(roundedRect: rect, cornerRadius: 12))
        maskLayer.path = fullPath.cgPath

        let corner: CGFloat = 24
        let brackets = UIBezierPath()
        // 左上
        brackets.move(to: CGPoint(x: rect.minX, y: rect.minY + corner))
        brackets.addLine(to: CGPoint(x: rect.minX, y: rect.minY))
        brackets.addLine(to: CGPoint(x: rect.minX + corner, y: rect.minY))
        // 右上
        brackets.move(to: CGPoint(x: rect.maxX - corner, y: rect.minY))
        brackets.addLine(to: CGPoint(x: rect.maxX, y: rect.minY))
        brackets.addLine(to: CGPoint(x: rect.maxX, y: rect.minY + corner))
        // 右下
        brackets.move(to: CGPoint(x: rect.maxX, y: rect.maxY - corner))
        brackets.addLine(to: CGPoint(x: rect.maxX, y: rect.maxY))
        brackets.addLine(to: CGPoint(x: rect.maxX - corner, y: rect.maxY))
        // 左下
        brackets.move(to: CGPoint(x: rect.minX + corner, y: rect.maxY))
        brackets.addLine(to: CGPoint(x: rect.minX, y: rect.maxY))
        brackets.addLine(to: CGPoint(x: rect.minX, y: rect.maxY - corner))
        frameLayer.path = brackets.cgPath
    }

    private func checkPermissionAndStart() {
        switch AVCaptureDevice.authorizationStatus(for: .video) {
        case .authorized:
            configureAndStartSession()
        case .notDetermined:
            AVCaptureDevice.requestAccess(for: .video) { [weak self] granted in
                DispatchQueue.main.async {
                    guard let self = self, !self.finished else { return }
                    if granted {
                        self.configureAndStartSession()
                    } else {
                        self.finish(error: "需要相机权限才能扫码，请在系统设置中开启")
                    }
                }
            }
        case .denied, .restricted:
            finish(error: "需要相机权限才能扫码，请在系统设置中开启")
        @unknown default:
            finish(error: "当前设备无法访问摄像头")
        }
    }

    private func configureAndStartSession() {
        sessionQueue.async { [weak self] in
            guard let self = self, !self.finished else { return }
            if !self.sessionConfigured {
                guard let device = AVCaptureDevice.default(for: .video) else {
                    DispatchQueue.main.async {
                        self.finish(error: "当前设备没有可用的摄像头")
                    }
                    return
                }
                do {
                    let input = try AVCaptureDeviceInput(device: device)
                    let output = AVCaptureMetadataOutput()
                    self.session.beginConfiguration()
                    guard self.session.canAddInput(input), self.session.canAddOutput(output) else {
                        self.session.commitConfiguration()
                        DispatchQueue.main.async {
                            self.finish(error: "初始化相机失败")
                        }
                        return
                    }
                    self.session.addInput(input)
                    self.session.addOutput(output)
                    // 须先 addOutput 再设置 metadataObjectTypes，否则 iOS 会抛异常。
                    guard output.availableMetadataObjectTypes.contains(.qr) else {
                        self.session.commitConfiguration()
                        DispatchQueue.main.async {
                            self.finish(error: "当前设备不支持二维码识别")
                        }
                        return
                    }
                    output.setMetadataObjectsDelegate(self, queue: DispatchQueue.main)
                    output.metadataObjectTypes = [.qr]
                    self.session.commitConfiguration()
                    self.sessionConfigured = true

                    DispatchQueue.main.async {
                        guard !self.finished else { return }
                        self.videoDevice = device
                        let preview = AVCaptureVideoPreviewLayer(session: self.session)
                        preview.videoGravity = .resizeAspectFill
                        preview.frame = self.view.bounds
                        self.view.layer.insertSublayer(preview, at: 0)
                        self.previewLayer = preview
                        self.updatePreviewOrientation()
                        self.torchButton.isHidden = !device.hasTorch
                    }
                } catch {
                    DispatchQueue.main.async {
                        self.finish(error: "打开相机失败：\(error.localizedDescription)")
                    }
                    return
                }
            }
            guard !self.finished else { return }
            if !self.session.isRunning {
                self.session.startRunning()
            }
        }
    }

    private func updatePreviewOrientation() {
        guard let connection = previewLayer?.connection, connection.isVideoOrientationSupported else {
            return
        }
        let orientation = view.window?.windowScene?.interfaceOrientation ?? .portrait
        switch orientation {
        case .landscapeLeft: connection.videoOrientation = .landscapeLeft
        case .landscapeRight: connection.videoOrientation = .landscapeRight
        case .portraitUpsideDown: connection.videoOrientation = .portraitUpsideDown
        default: connection.videoOrientation = .portrait
        }
    }

    private func stopSession() {
        let device = videoDevice
        sessionQueue.async { [session] in
            if let device = device, device.hasTorch, device.torchMode != .off {
                // lockForConfiguration 失败时不得修改 torchMode 或调用 unlockForConfiguration，避免抛异常。
                if (try? device.lockForConfiguration()) != nil {
                    device.torchMode = .off
                    device.unlockForConfiguration()
                }
            }
            if session.isRunning {
                session.stopRunning()
            }
        }
    }

    func metadataOutput(
        _ output: AVCaptureMetadataOutput,
        didOutput metadataObjects: [AVMetadataObject],
        from connection: AVCaptureConnection
    ) {
        guard !finished,
              let code = metadataObjects
                  .compactMap({ $0 as? AVMetadataMachineReadableCodeObject })
                  .first(where: { $0.type == .qr }),
              let value = code.stringValue,
              !value.isEmpty
        else {
            return
        }
        UIImpactFeedbackGenerator(style: .medium).impactOccurred()
        finish(code: value)
    }

    @objc private func onCancel() {
        finishCancelled()
    }

    @objc private func onToggleTorch() {
        guard let device = videoDevice, device.hasTorch else { return }
        do {
            try device.lockForConfiguration()
            torchEnabled.toggle()
            device.torchMode = torchEnabled ? .on : .off
            device.unlockForConfiguration()
            torchButton.setTitle(torchEnabled ? "关灯" : "手电筒", for: .normal)
        } catch {
            torchButton.isHidden = true
        }
    }

    private func finish(code: String) {
        guard !finished else { return }
        finished = true
        stopSession()
        dismiss(animated: true) {
            QrScannerLauncher.notifyCode(code)
        }
    }

    private func finish(error message: String) {
        guard !finished else { return }
        finished = true
        stopSession()
        if presentingViewController != nil && !isBeingDismissed {
            dismiss(animated: true) {
                QrScannerLauncher.notifyError(message)
            }
        } else {
            QrScannerLauncher.notifyError(message)
        }
    }

    private func finishCancelled() {
        guard !finished else { return }
        finished = true
        stopSession()
        dismiss(animated: true) {
            QrScannerLauncher.notifyCancelled()
        }
    }
}
