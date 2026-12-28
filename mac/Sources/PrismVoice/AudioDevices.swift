import CoreAudio
import Foundation

public struct AudioDevice: Sendable, Hashable, Identifiable {
    /// Stays the same when the device is connected again.
    public let id: String
    public let name: String
    public let number: AudioDeviceID
}

/// The microphones and speakers of this Mac.
public struct AudioDevices: Sendable, Hashable {
    public let inputs: [AudioDevice]
    public let outputs: [AudioDevice]

    public static func current() -> AudioDevices {
        let all = numbers()
        return AudioDevices(inputs: all.compactMap { device($0, kAudioObjectPropertyScopeInput) }, outputs: all.compactMap { device($0, kAudioObjectPropertyScopeOutput) })
    }

    /// A value each time a device is connected or disconnected.
    public static var changes: AsyncStream<Void> {
        AsyncStream { stream in
            let queue = DispatchQueue(label: "audio-devices")
            let block: AudioObjectPropertyListenerBlock = { _, _ in stream.yield() }
            nonisolated(unsafe) let listener = block
            var list = address(kAudioHardwarePropertyDevices)
            AudioObjectAddPropertyListenerBlock(AudioObjectID(kAudioObjectSystemObject), &list, queue, listener)
            stream.onTermination = { _ in
                var list = address(kAudioHardwarePropertyDevices)
                AudioObjectRemovePropertyListenerBlock(AudioObjectID(kAudioObjectSystemObject), &list, queue, listener)
            }
        }
    }

    private static func address(_ selector: AudioObjectPropertySelector, _ scope: AudioObjectPropertyScope = kAudioObjectPropertyScopeGlobal) -> AudioObjectPropertyAddress {
        AudioObjectPropertyAddress(mSelector: selector, mScope: scope, mElement: kAudioObjectPropertyElementMain)
    }

    private static func numbers() -> [AudioDeviceID] {
        var list = address(kAudioHardwarePropertyDevices)
        var size: UInt32 = 0
        let system = AudioObjectID(kAudioObjectSystemObject)
        guard AudioObjectGetPropertyDataSize(system, &list, 0, nil, &size) == noErr else { return [] }
        var numbers = [AudioDeviceID](repeating: 0, count: Int(size) / MemoryLayout<AudioDeviceID>.size)
        guard AudioObjectGetPropertyData(system, &list, 0, nil, &size, &numbers) == noErr else { return [] }
        return numbers
    }

    private static func device(_ number: AudioDeviceID, _ scope: AudioObjectPropertyScope) -> AudioDevice? {
        var streams = address(kAudioDevicePropertyStreams, scope)
        var size: UInt32 = 0
        guard AudioObjectGetPropertyDataSize(number, &streams, 0, nil, &size) == noErr, size > 0,
              let id = text(number, kAudioDevicePropertyDeviceUID), let name = text(number, kAudioObjectPropertyName)
        else { return nil }
        return AudioDevice(id: id, name: name, number: number)
    }

    private static func text(_ number: AudioDeviceID, _ selector: AudioObjectPropertySelector) -> String? {
        var name = address(selector)
        var value: Unmanaged<CFString>?
        var size = UInt32(MemoryLayout<Unmanaged<CFString>?>.size)
        guard AudioObjectGetPropertyData(number, &name, 0, nil, &size, &value) == noErr else { return nil }
        return value?.takeRetainedValue() as String?
    }
}
