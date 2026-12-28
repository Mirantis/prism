import AppKit
import PrismRuntime
import Synchronization
import Testing

@testable import PrismComputer

/// A computer's socket that a test plays by hand.
private final class Computer: SocketTransport, SocketLink {
    private struct Closed: Error {}
    private let frames = AsyncStream.makeStream(of: SocketFrame.self)
    private let inputs = Mutex<[JSONValue]>([])

    func open(_ url: URL) -> any SocketLink { self }
    func receive() async throws -> SocketFrame {
        for await frame in frames.stream { return frame }
        throw Closed()
    }
    func send(_ frame: SocketFrame) async throws {
        guard case .text(let text) = frame else { return }
        let input = try JSONDecoder().decode(JSONValue.self, from: Data(text.utf8))
        inputs.withLock { $0.append(input) }
    }
    func close() { frames.continuation.finish() }
    var closeCode: Int { 0 }
    func say(_ frame: SocketFrame) { frames.continuation.yield(frame) }
    var sent: [JSONValue] { inputs.withLock { $0 } }
}

@MainActor
private func until(_ condition: () -> Bool) async {
    for _ in 0..<1000 where !condition() { try? await Task.sleep(for: .milliseconds(2)) }
}

@MainActor
@Suite struct ScreenStreamTests {
    @Test func showsVideoPicturesAndSound() async throws {
        let computer = Computer()
        let stream = ScreenStream(url: URL(string: "ws://example.test")!, transport: computer)
        var (samples, images, sound) = (0, 0, Data())
        stream.show = { picture in if case .sample = picture { samples += 1 } else { images += 1 } }
        stream.sound = { sound += $0 }
        stream.start()
        computer.say(.text(#"{"type":"computer_state","clientId":"me","computerId":"agent","screen":true,"available":true,"running":true}"#))
        computer.say(.data(Data([3, 1]) + (try GreyPicture.h264(width: 320, height: 240))))
        computer.say(.data(Data([2, 0, 7, 8])))
        await until { !sound.isEmpty }
        #expect(stream.client == "me" && stream.state?.running == true)
        #expect(samples == 1 && stream.hasPicture && stream.size == CGSize(width: 320, height: 240))
        #expect(sound == Data([7, 8]))

        let png = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: 4, pixelsHigh: 2, bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
                                   colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!.representation(using: .png, properties: [:])!
        computer.say(.text("{\"type\":\"screen\",\"data\":\"\(png.base64EncodedString())\"}"))
        await until { images == 1 }
        #expect(stream.size == CGSize(width: 4, height: 2))

        computer.say(.text(#"{"type":"computer_state","clientId":"me","computerId":"agent","screen":false}"#))
        await until { !stream.hasPicture }
        #expect(!stream.hasPicture)
        stream.stop()
    }

    @Test func inputGoesOutInTheOrderItWasMade() async {
        let computer = Computer()
        let stream = ScreenStream(url: URL(string: "ws://example.test")!, transport: computer)
        stream.start()
        computer.say(.text(#"{"type":"error","message":"Busy"}"#))
        await until { stream.message == "Busy" }
        for x in 0..<50 { stream.send(.pointer(CGPoint(x: x, y: 1))) }
        stream.send(.button("left", isDown: true))
        await until { computer.sent.count == 51 }
        #expect(computer.sent.prefix(50).compactMap { $0["x"]?.number } == (0..<50).map(Double.init))
        #expect(computer.sent.last?["down"] == .bool(true))
        stream.stop()
    }

    @Test func aLostConnectionSaysSo() async {
        let computer = Computer()
        let stream = ScreenStream(url: URL(string: "ws://example.test")!, transport: computer)
        stream.start()
        computer.say(.text(#"{"type":"computer_state","clientId":"me","screen":true}"#))
        await until { stream.client != nil }
        computer.close()
        await until { stream.client == nil }
        #expect(stream.message == "Reconnecting to the computer…")
        stream.stop()
    }

    @Test(arguments: [
        (36, "\r", [], "Enter", "Enter"), (123, "\u{F702}", [.function], "ArrowLeft", "ArrowLeft"),
        (0, "a", [], "a", "KeyA"), (0, "A", [.shift], "A", "KeyA"), (8, "c", [.command], "c", "KeyC"),
    ] as [(UInt16, String, NSEvent.ModifierFlags, String, String)])
    func keysHaveTheNamesThatABrowserGives(code: UInt16, characters: String, flags: NSEvent.ModifierFlags, key: String, name: String) throws {
        let event = try #require(NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: flags, timestamp: 0, windowNumber: 0, context: nil, characters: characters,
                                                  charactersIgnoringModifiers: characters, isARepeat: false, keyCode: code))
        guard case .key(let gotKey, let gotCode, _, _, let shift, let command)? = KeyNames.input(event) else { return #expect(Bool(false)) }
        #expect(gotKey == key && gotCode == name)
        #expect(shift == flags.contains(.shift) && command == flags.contains(.command))
    }
}
