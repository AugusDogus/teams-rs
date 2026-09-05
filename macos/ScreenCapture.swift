import AppKit
import ScreenCaptureKit

// The system picker grants access only to the display or window the user picks.
// stdout carries little-endian width/height followed by tightly packed BGRA.
final class ScreenCapture: NSObject, SCContentSharingPickerObserver, SCStreamOutput, SCStreamDelegate {
    private var stream: SCStream?
    private let queue = DispatchQueue(label: "teams.screen.frames")

    override init() {
        super.init()
        let picker = SCContentSharingPicker.shared
        var config = SCContentSharingPickerConfiguration()
        config.allowedPickerModes = [.singleDisplay, .singleWindow]
        config.allowsChangingSelectedContent = false
        picker.defaultConfiguration = config
        picker.add(self)
        picker.isActive = true
        DispatchQueue.main.async { picker.present() }
    }

    func contentSharingPicker(_ picker: SCContentSharingPicker, didUpdateWith filter: SCContentFilter, for stream: SCStream?) {
        guard self.stream == nil else { return }
        let config = SCStreamConfiguration()
        let bounds = filter.contentRect
        let scale = min(1, min(1920 / max(1, bounds.width), 1080 / max(1, bounds.height)))
        config.width = max(2, Int(bounds.width * scale) / 2 * 2)
        config.height = max(2, Int(bounds.height * scale) / 2 * 2)
        config.pixelFormat = kCVPixelFormatType_32BGRA
        config.minimumFrameInterval = CMTime(value: 1, timescale: 15)
        config.queueDepth = 3
        config.showsCursor = true
        let capture = SCStream(filter: filter, configuration: config, delegate: self)
        self.stream = capture
        do {
            try capture.addStreamOutput(self, type: .screen, sampleHandlerQueue: queue)
            capture.startCapture { error in
                if let error = error { fail("Screen sharing could not start: \(error.localizedDescription)") }
            }
        } catch {
            fail("Screen sharing could not start: \(error.localizedDescription)")
        }
    }

    func contentSharingPicker(_ picker: SCContentSharingPicker, didCancelFor stream: SCStream?) { exit(0) }
    func contentSharingPickerStartDidFailWithError(_ error: Error) {
        fail("Screen picker could not open: \(error.localizedDescription)")
    }
    func stream(_ stream: SCStream, didStopWithError error: Error) {
        fail("Screen sharing stopped: \(error.localizedDescription)")
    }

    func stream(_ stream: SCStream, didOutputSampleBuffer sampleBuffer: CMSampleBuffer, of type: SCStreamOutputType) {
        guard type == .screen, sampleBuffer.isValid,
              let buffer = sampleBuffer.imageBuffer else { return }
        guard CVPixelBufferLockBaseAddress(buffer, .readOnly) == kCVReturnSuccess else { return }
        defer { CVPixelBufferUnlockBaseAddress(buffer, .readOnly) }
        guard let base = CVPixelBufferGetBaseAddress(buffer) else { return }
        let width = CVPixelBufferGetWidth(buffer)
        let height = CVPixelBufferGetHeight(buffer)
        let stride = CVPixelBufferGetBytesPerRow(buffer)
        var header = [UInt32(width).littleEndian, UInt32(height).littleEndian]
        var data = header.withUnsafeMutableBytes { Data($0) }
        for y in 0..<height { data.append(base.advanced(by: y * stride).assumingMemoryBound(to: UInt8.self), count: width * 4) }
        do { try FileHandle.standardOutput.write(contentsOf: data) }
        catch { exit(0) } // The parent stopped capture or exited.
    }
}
