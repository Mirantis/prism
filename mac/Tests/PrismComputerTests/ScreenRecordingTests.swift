import Foundation
import PrismRuntime
import Testing

@testable import PrismComputer

@Suite struct ScreenRecordingTests {
    private func grey(_ value: UInt8) -> [UInt8] { Array(repeating: value, count: ScreenRecording.greySize.width * ScreenRecording.greySize.height) }

    @Test func keepsAPictureOnlyWhenTheScreenChanged() {
        var recording = ScreenRecording()
        var made = 0
        for (at, value) in [(0, UInt8(10)), (500, 10), (1000, 11), (1500, 90), (2000, 90)] {
            recording.take(grey(value), at: at) {
                made += 1
                return Data([value])
            }
        }
        #expect(recording.pictures.map(\.at) == [0, 1500])
        #expect(made == 2)
    }

    @Test func aLongRecordingKeepsItsEndsAndItsLargestChanges() {
        var recording = ScreenRecording()
        for index in 0..<60 { recording.take(grey(UInt8(index * 4)), at: index) { Data() } }
        #expect(recording.pictures.count == ScreenRecording.most)
        #expect(recording.pictures.first?.at == 0 && recording.pictures.last?.at == 59)
        #expect(recording.pictures.map(\.at) == recording.pictures.map(\.at).sorted())
    }

    @Test func aRecordingGoesOutAsTheRuntimeReadsIt() {
        #expect(ScreenInput.recordingStarted.json == ["type": "recording_started"])
        #expect(ScreenInput.recorded(Data([1, 2]), at: 40).json == ["type": "recording_frame", "data": "AQI=", "at": 40])
        #expect(ScreenInput.recordingStopped(milliseconds: 900, reason: "share_ended").json == ["type": "recording_stopped", "ms": 900, "reason": "share_ended"])
    }
}
