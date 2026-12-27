import CoreImage
import ScreenCaptureKit
import Synchronization

/// Turns the pictures of a capture into JPEG, on the capture's own queue.
final class ScreenShareOutput: NSObject, SCStreamOutput, SCStreamDelegate, Sendable {
    private struct State {
        var size: CGSize
        var recording: (pictures: ScreenRecording, start: Date)?
        /// The newest picture, which a recording begins with: a screen that stays still sends no other.
        var last: (grey: [UInt8], jpeg: Data)?
    }

    private let state: Mutex<State>
    private let context = CIContext()
    private let share: @Sendable (Data, Int, Int) -> Void
    private let ended: @Sendable () -> Void

    init(size: CGSize, share: @escaping @Sendable (Data, Int, Int) -> Void, ended: @escaping @Sendable () -> Void) {
        state = Mutex(State(size: size))
        (self.share, self.ended) = (share, ended)
    }

    var size: CGSize {
        get { state.withLock { $0.size } }
        set { state.withLock { $0.size = newValue } }
    }

    func startRecording() {
        state.withLock { state in
            var pictures = ScreenRecording()
            if let last = state.last { pictures.take(last.grey, at: 0) { last.jpeg } }
            state.recording = (pictures, Date())
        }
    }

    func stopRecording() -> [ScreenRecording.Picture] {
        state.withLock { state in
            defer { state.recording = nil }
            return state.recording?.pictures.pictures ?? []
        }
    }

    func stream(_ stream: SCStream, didOutputSampleBuffer sample: CMSampleBuffer, of type: SCStreamOutputType) {
        guard let pixels = sample.imageBuffer else { return }
        let image = CIImage(cvPixelBuffer: pixels)
        let grey = grey(image)
        let isRecorded = state.withLock { state in
            guard let recording = state.recording else { return false }
            state.recording?.pictures.take(grey, at: Int(Date().timeIntervalSince(recording.start) * 1000)) { jpeg(image) }
            return true
        }
        guard !isRecorded, let data = jpeg(image) else { return }
        state.withLock { $0.last = (grey, data) }
        share(data, Int(image.extent.width), Int(image.extent.height))
    }

    /// The person ended the capture in the menu bar, or its window closed.
    func stream(_ stream: SCStream, didStopWithError error: any Error) { ended() }

    private func jpeg(_ image: CIImage) -> Data? {
        guard let space = CGColorSpace(name: CGColorSpace.sRGB) else { return nil }
        return context.jpegRepresentation(of: image, colorSpace: space, options: [CIImageRepresentationOption(rawValue: kCGImageDestinationLossyCompressionQuality as String): 0.6])
    }

    private func grey(_ image: CIImage) -> [UInt8] {
        let (width, height) = ScreenRecording.greySize
        var bytes = [UInt8](repeating: 0, count: width * height)
        let small = image.transformed(by: CGAffineTransform(scaleX: CGFloat(width) / image.extent.width, y: CGFloat(height) / image.extent.height), highQualityDownsample: true)
        context.render(small, toBitmap: &bytes, rowBytes: width, bounds: CGRect(x: 0, y: 0, width: width, height: height), format: .L8, colorSpace: CGColorSpace(name: CGColorSpace.linearGray))
        return bytes
    }
}
