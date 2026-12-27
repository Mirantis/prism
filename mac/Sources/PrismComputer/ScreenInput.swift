import Foundation
import PrismRuntime

/// What a person does on a computer's screen.
public enum ScreenInput: Sendable, Equatable {
    case pointer(CGPoint)
    case button(String, isDown: Bool)
    case wheel(Double)
    case key(String, code: String, control: Bool, option: Bool, shift: Bool, command: Bool)
    case text(String)
    case sharing(Bool)
    /// A picture of this Mac's screen, as JPEG.
    case shared(Data, width: Int, height: Int)
    case recordingStarted
    /// A picture of a recording, and when it was taken, in milliseconds.
    case recorded(Data, at: Int)
    /// The reason is `user`, `limit` or `share_ended`.
    case recordingStopped(milliseconds: Int, reason: String)
    case recordingCancelled

    var json: JSONValue {
        switch self {
        case .pointer(let point): ["type": "pointer", "x": .number(point.x), "y": .number(point.y)]
        case .button(let name, let isDown): ["type": "pointer_button", "button": .string(name), "down": .bool(isDown)]
        case .wheel(let dy): ["type": "wheel", "dy": .number(dy)]
        case .key(let key, let code, let control, let option, let shift, let command):
            ["type": "key", "key": .string(key), "code": .string(code), "ctrl": .bool(control), "alt": .bool(option), "shift": .bool(shift), "meta": .bool(command)]
        case .text(let text): ["type": "text", "text": .string(text)]
        case .sharing(let isOn): ["type": .string(isOn ? "user_screen_started" : "user_screen_stopped")]
        case .recordingStarted: ["type": "recording_started"]
        case .recorded(let data, let at): ["type": "recording_frame", "data": .string(data.base64EncodedString()), "at": .number(Double(at))]
        case .recordingStopped(let milliseconds, let reason): ["type": "recording_stopped", "ms": .number(Double(milliseconds)), "reason": .string(reason)]
        case .recordingCancelled: ["type": "recording_cancelled"]
        case .shared(let data, let width, let height): ["type": "user_screen", "data": .string(data.base64EncodedString()), "width": .number(Double(width)), "height": .number(Double(height))]
        }
    }
}
