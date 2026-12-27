import AppKit

/// The names that the runtime uses for keys, which are the ones of web browsers.
enum KeyNames {
    private static let special: [UInt16: String] = [
        36: "Enter", 76: "Enter", 48: "Tab", 51: "Backspace", 117: "Delete", 123: "ArrowLeft", 124: "ArrowRight", 125: "ArrowDown", 126: "ArrowUp",
        115: "Home", 119: "End", 116: "PageUp", 121: "PageDown", 122: "F1", 120: "F2", 99: "F3", 118: "F4", 96: "F5", 97: "F6", 98: "F7", 100: "F8", 101: "F9", 109: "F10", 103: "F11", 111: "F12",
    ]
    private static let codes: [UInt16: String] = [
        0: "KeyA", 11: "KeyB", 8: "KeyC", 2: "KeyD", 14: "KeyE", 3: "KeyF", 5: "KeyG", 4: "KeyH", 34: "KeyI", 38: "KeyJ", 40: "KeyK", 37: "KeyL", 46: "KeyM", 45: "KeyN", 31: "KeyO",
        35: "KeyP", 12: "KeyQ", 15: "KeyR", 1: "KeyS", 17: "KeyT", 32: "KeyU", 9: "KeyV", 13: "KeyW", 7: "KeyX", 16: "KeyY", 6: "KeyZ", 29: "Digit0", 18: "Digit1", 19: "Digit2",
        20: "Digit3", 21: "Digit4", 23: "Digit5", 22: "Digit6", 26: "Digit7", 28: "Digit8", 25: "Digit9", 49: "Space", 27: "Minus", 24: "Equal", 33: "BracketLeft", 30: "BracketRight",
        42: "Backslash", 41: "Semicolon", 39: "Quote", 43: "Comma", 47: "Period", 44: "Slash", 50: "Backquote", 76: "NumpadEnter",
    ]

    static func input(_ event: NSEvent) -> ScreenInput? {
        let name = special[event.keyCode] ?? event.characters(byApplyingModifiers: event.modifierFlags.intersection([.shift, .option])) ?? ""
        guard !name.isEmpty else { return nil }
        let flags = event.modifierFlags
        return .key(name, code: codes[event.keyCode] ?? name, control: flags.contains(.control), option: flags.contains(.option), shift: flags.contains(.shift), command: flags.contains(.command))
    }
}
