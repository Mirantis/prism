import Observation
import ScreenCaptureKit

/// Shows the agent a window or a display of this Mac, one picture a second. macOS's own picker chooses what.
/// A recording keeps the pictures where the screen changed instead, and sends them when it ends.
@MainActor
@Observable
public final class ScreenShare: NSObject {
    public private(set) var isSharing = false
    /// When the recording under way began.
    public private(set) var recordingStart: Date?
    public private(set) var error: String?
    /// The recording ended, however it did.
    @ObservationIgnored public var onRecordingEnd: () -> Void = {}
    @ObservationIgnored private var output: ScreenShareOutput?
    @ObservationIgnored private var stream: SCStream?
    @ObservationIgnored private var send: (ScreenInput) -> Void = { _ in }
    @ObservationIgnored private var recordsNext = false
    /// False once nobody waits for what the person chooses in the picker.
    @ObservationIgnored private var isWanted = false
    @ObservationIgnored private var limit: Task<Void, Never>?

    /// Opens the picker, and shares what the person chooses. With `records`, a recording of it starts at once.
    public func choose(records: Bool = false, send: @escaping (ScreenInput) -> Void) {
        self.send = send
        recordsNext = records
        error = nil
        if isSharing { return records ? record() : () }
        isWanted = true
        let picker = SCContentSharingPicker.shared
        picker.add(self)
        picker.isActive = true
        picker.present()
    }

    /// Ends the share. A recording that is under way goes to the agent first.
    public func stop() {
        endRecording("user")
        closePicker()
        guard isSharing else { return }
        isSharing = false
        send(.sharing(false))
        let old = stream
        (stream, output) = (nil, nil)
        Task { try? await old?.stopCapture() }
    }

    private func closePicker() {
        guard isWanted else { return }
        isWanted = false
        SCContentSharingPicker.shared.remove(self)
        SCContentSharingPicker.shared.isActive = false
    }

    /// Ends the share and throws the recording away, because it can't arrive any more.
    public func abandon(_ reason: String? = nil) {
        if recordingStart != nil {
            limit?.cancel()
            recordingStart = nil
            send(.recordingCancelled)
            onRecordingEnd()
            error = reason
        }
        stop()
    }

    private func record() {
        guard let output, recordingStart == nil else { return }
        recordingStart = Date()
        output.startRecording()
        send(.recordingStarted)
        Task { [stream] in try? await stream?.updateConfiguration(Self.configuration(output.size, every: 0.25)) }
        limit = Task { [weak self] in
            try? await Task.sleep(for: ScreenRecording.longest)
            if !Task.isCancelled { self?.finish("limit") }
        }
    }

    private func finish(_ reason: String) {
        endRecording(reason)
        stop()
    }

    private func endRecording(_ reason: String) {
        guard let start = recordingStart else { return }
        limit?.cancel()
        recordingStart = nil
        for picture in output?.stopRecording() ?? [] { send(.recorded(picture.jpeg, at: picture.at)) }
        send(.recordingStopped(milliseconds: Int(Date().timeIntervalSince(start) * 1000), reason: reason))
        onRecordingEnd()
    }

    private func start(_ filter: SCContentFilter) async {
        guard isWanted else { return }
        let points = filter.contentRect.size
        let scale = min(1, 1280 / max(points.width * CGFloat(filter.pointPixelScale), 1)) * CGFloat(filter.pointPixelScale)
        let size = CGSize(width: points.width * scale, height: points.height * scale)
        if let stream {
            // The person chose something else while sharing.
            output?.size = size
            try? await stream.updateContentFilter(filter)
            try? await stream.updateConfiguration(Self.configuration(size, every: recordingStart == nil ? 1 : 0.25))
            return
        }
        let output = ScreenShareOutput(size: size) { [weak self] data, width, height in
            Task { @MainActor in if self?.isSharing == true { self?.send(.shared(data, width: width, height: height)) } }
        } ended: { [weak self] in
            Task { @MainActor in self?.finish("share_ended") }
        }
        let next = SCStream(filter: filter, configuration: Self.configuration(size, every: 1), delegate: output)
        do {
            try next.addStreamOutput(output, type: .screen, sampleHandlerQueue: DispatchQueue(label: "screen-share"))
            try await next.startCapture()
            // The call can end while macOS starts the capture.
            guard isWanted else {
                try? await next.stopCapture()
                return
            }
            (stream, self.output, isSharing) = (next, output, true)
            send(.sharing(true))
            if recordsNext { record() }
        } catch {
            closePicker()
            self.error = error.localizedDescription
        }
    }

    private static func configuration(_ size: CGSize, every seconds: Double) -> SCStreamConfiguration {
        let settings = SCStreamConfiguration()
        settings.width = Int(size.width)
        settings.height = Int(size.height)
        settings.minimumFrameInterval = CMTime(seconds: seconds, preferredTimescale: 100)
        return settings
    }
}

extension ScreenShare: SCContentSharingPickerObserver {
    public nonisolated func contentSharingPicker(_ picker: SCContentSharingPicker, didCancelFor stream: SCStream?) {
        Task { @MainActor in if !self.isSharing { self.closePicker() } }
    }
    public nonisolated func contentSharingPicker(_ picker: SCContentSharingPicker, didUpdateWith filter: SCContentFilter, for stream: SCStream?) {
        nonisolated(unsafe) let filter = filter
        Task { @MainActor in await self.start(filter) }
    }
    public nonisolated func contentSharingPickerStartDidFailWithError(_ error: any Error) {
        let text = error.localizedDescription
        Task { @MainActor in
            self.closePicker()
            self.error = text
        }
    }
}
