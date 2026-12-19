@preconcurrency import AVFoundation
import SwiftUI
import UIKit

/// Live camera view that reads the first QR code it sees. Shows a clear
/// message when there is no camera (for example on Simulator) or when the user
/// has declined camera access.
struct QRCodeScannerView: UIViewControllerRepresentable {
    let onCode: (String) -> Void

    func makeUIViewController(context: Context) -> QRCodeScannerController {
        QRCodeScannerController(onCode: onCode)
    }

    func updateUIViewController(_ controller: QRCodeScannerController, context: Context) {}
}

final class QRCodeScannerController: UIViewController, @preconcurrency AVCaptureMetadataOutputObjectsDelegate {
    private let onCode: (String) -> Void
    private let session = AVCaptureSession()
    private let sessionQueue = DispatchQueue(label: "org.moltis.ios.qr.session", qos: .userInitiated)
    private var preview: AVCaptureVideoPreviewLayer?
    private var reported = false
    private var stopped = false

    init(onCode: @escaping (String) -> Void) {
        self.onCode = onCode
        super.init(nibName: nil, bundle: nil)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("not used from a storyboard")
    }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .black
        Task { await setUp() }
    }

    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        preview?.frame = view.bounds
    }

    override func viewWillDisappear(_ animated: Bool) {
        super.viewWillDisappear(animated)
        stopped = true
        let captureSession = session
        sessionQueue.async { captureSession.stopRunning() }
    }

    private func setUp() async {
        guard await AVCaptureDevice.requestAccess(for: .video) else {
            showMessage("Camera access is off. Allow it in Settings, or paste a pairing link below.")
            return
        }
        guard !stopped else { return }
        guard let camera = AVCaptureDevice.default(for: .video),
              let input = try? AVCaptureDeviceInput(device: camera),
              session.canAddInput(input) else {
            showMessage("No camera available here. Paste a pairing link below.")
            return
        }
        session.addInput(input)

        let output = AVCaptureMetadataOutput()
        guard session.canAddOutput(output) else {
            showMessage("The camera cannot read QR codes on this device.")
            return
        }
        session.addOutput(output)
        guard output.availableMetadataObjectTypes.contains(.qr) else {
            session.removeOutput(output)
            showMessage("This camera cannot read QR codes. Pick a nearby Moltis above or paste a link.")
            return
        }
        output.setMetadataObjectsDelegate(self, queue: .main)
        output.metadataObjectTypes = [.qr]

        let previewLayer = AVCaptureVideoPreviewLayer(session: session)
        previewLayer.videoGravity = .resizeAspectFill
        previewLayer.frame = view.bounds
        view.layer.addSublayer(previewLayer)
        preview = previewLayer

        guard !stopped else { return }
        let captureSession = session
        sessionQueue.async { captureSession.startRunning() }
    }

    private func showMessage(_ text: String) {
        let label = UILabel()
        label.text = text
        label.textColor = .secondaryLabel
        label.font = .preferredFont(forTextStyle: .footnote)
        label.numberOfLines = 0
        label.textAlignment = .center
        label.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(label)
        NSLayoutConstraint.activate([
            label.centerYAnchor.constraint(equalTo: view.centerYAnchor),
            label.leadingAnchor.constraint(equalTo: view.leadingAnchor, constant: 24),
            label.trailingAnchor.constraint(equalTo: view.trailingAnchor, constant: -24)
        ])
    }

    func metadataOutput(
        _ output: AVCaptureMetadataOutput,
        didOutput objects: [AVMetadataObject],
        from connection: AVCaptureConnection
    ) {
        guard !reported,
              let code = objects.compactMap({ $0 as? AVMetadataMachineReadableCodeObject }).first?.stringValue else {
            return
        }
        reported = true
        UINotificationFeedbackGenerator().notificationOccurred(.success)
        let captureSession = session
        sessionQueue.async { captureSession.stopRunning() }
        onCode(code)
    }
}
