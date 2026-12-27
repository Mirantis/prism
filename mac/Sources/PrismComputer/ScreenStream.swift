import CoreMedia
import Foundation
import ImageIO
import Observation
import PrismRuntime

/// The live screen of one computer, on a socket of its own.
@MainActor
@Observable
public final class ScreenStream {
    public enum Picture { case sample(CMSampleBuffer), image(CGImage) }

    public private(set) var client: String?
    public private(set) var state: ComputerStatus?
    public private(set) var hasPicture = false
    public private(set) var message: String?
    public private(set) var size = CGSize.zero
    @ObservationIgnored public var show: (Picture) -> Void = { _ in }
    /// Sound of the computer: 16-bit samples of one channel, 48,000 a second.
    @ObservationIgnored public var sound: (Data) -> Void = { _ in }
    /// The runtime began to record, so the microphone goes to the recording.
    @ObservationIgnored public var onRecording: () -> Void = {}
    @ObservationIgnored private let url: URL
    @ObservationIgnored private let transport: any SocketTransport
    @ObservationIgnored private var link: (any SocketLink)?
    @ObservationIgnored private var running: Task<Void, Never>?
    @ObservationIgnored private var decoder = VideoDecoder()

    public init(url: URL, transport: any SocketTransport = URLSessionTransport()) {
        self.url = url
        self.transport = transport
    }

    public func start() {
        guard running == nil else { return }
        running = Task { [weak self] in
            while !Task.isCancelled {
                await self?.receive()
                guard !Task.isCancelled else { return }
                try? await Task.sleep(for: .seconds(2))
            }
        }
    }

    public func stop() {
        running?.cancel()
        running = nil
        link?.close()
        link = nil
    }

    private func receive() async {
        let link = transport.open(url)
        self.link = link
        while let frame = try? await link.receive() {
            switch frame {
            case .text(let text): handle(text)
            case .data(let data): handle(data)
            }
        }
        guard !Task.isCancelled else { return }
        (client, state, hasPicture, decoder) = (nil, nil, false, VideoDecoder())
        message = "Reconnecting to the computer…"
    }

    private func handle(_ text: String) {
        guard let frame = try? JSONDecoder().decode(JSONValue.self, from: Data(text.utf8)) else { return }
        switch frame["type"]?.string {
        case "computer_state":
            client = frame["clientId"]?.string
            state = try? Wire.decoder().decode(ComputerStatus.self, from: Data(text.utf8))
            message = nil
            if state?.screen != true { hasPicture = false }
        case "screen_start": decoder = VideoDecoder()
        case "screen":
            guard let data = frame["data"]?.string.flatMap({ Data(base64Encoded: $0) }), let source = CGImageSourceCreateWithData(data as CFData, nil),
                  let image = CGImageSourceCreateImageAtIndex(source, 0, nil) else { return }
            present(.image(image), CGSize(width: image.width, height: image.height))
        case "recording_started": onRecording()
        case "error": message = frame["message"]?.string
        default: break
        }
    }

    /// The first byte is the kind, 2 for sound and 3 for video, and the second marks a full picture.
    private func handle(_ data: Data) {
        guard data.count > 2 else { return }
        let body = data.dropFirst(2)
        switch data[data.startIndex] {
        case 2: sound(Data(body))
        case 3: if let sample = decoder.sample(Data(body)) { present(.sample(sample), decoder.size) }
        default: break
        }
    }

    private func present(_ picture: Picture, _ next: CGSize) {
        if size != next { size = next }
        if !hasPicture { hasPicture = true }
        show(picture)
    }

    public func send(_ input: ScreenInput) {
        guard let link, let text = String(data: (try? JSONEncoder().encode(input.json)) ?? Data(), encoding: .utf8) else { return }
        let last = sending
        sending = Task {
            await last?.value
            try? await link.send(.text(text))
        }
    }
    /// Input goes out in the order that it was made.
    @ObservationIgnored private var sending: Task<Void, Never>?
}
