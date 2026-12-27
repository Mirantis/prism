import AppKit
import Carbon.HIToolbox

/// A shortcut that works while another app is in front. macOS needs no permission for it.
@MainActor
final class GlobalShortcut {
    private static var actions: [UInt32: () -> Void] = [:]
    private static var handler: EventHandlerRef?
    private static var next: UInt32 = 1
    private let id: UInt32
    private var key: EventHotKeyRef?

    /// `nil` when another app has the shortcut.
    init?(_ shortcut: Shortcut, action: @escaping () -> Void) {
        guard let code = shortcut.keyCode.map(UInt32.init) ?? Self.code(of: shortcut.key) else { return nil }
        id = Self.next
        Self.next += 1
        Self.install()
        var modifiers: UInt32 = 0
        for (flag, value) in [(NSEvent.ModifierFlags.command, cmdKey), (.option, optionKey), (.control, controlKey), (.shift, shiftKey)] where shortcut.modifiers.contains(flag) { modifiers |= UInt32(value) }
        guard RegisterEventHotKey(code, modifiers, EventHotKeyID(signature: 0x5052_534D, id: id), GetApplicationEventTarget(), 0, &key) == noErr else { return nil }
        Self.actions[id] = action
    }

    isolated deinit {
        if let key { UnregisterEventHotKey(key) }
        Self.actions[id] = nil
    }

    private static func install() {
        guard handler == nil else { return }
        var kind = EventTypeSpec(eventClass: OSType(kEventClassKeyboard), eventKind: UInt32(kEventHotKeyPressed))
        InstallEventHandler(GetApplicationEventTarget(), { _, event, _ in
            var id = EventHotKeyID()
            GetEventParameter(event, EventParamName(kEventParamDirectObject), EventParamType(typeEventHotKeyID), nil, MemoryLayout<EventHotKeyID>.size, nil, &id)
            let number = id.id
            MainActor.assumeIsolated { GlobalShortcut.actions[number]?() }
            return noErr
        }, 1, &kind, nil, &handler)
    }

    /// The key that types a character on the person's keyboard.
    private static func code(of character: String) -> UInt32? {
        guard let source = TISCopyCurrentASCIICapableKeyboardLayoutInputSource()?.takeRetainedValue(), let data = TISGetInputSourceProperty(source, kTISPropertyUnicodeKeyLayoutData) else { return nil }
        let layout = Unmanaged<CFData>.fromOpaque(data).takeUnretainedValue() as Data
        return layout.withUnsafeBytes { bytes in
            guard let keyboard = bytes.bindMemory(to: UCKeyboardLayout.self).baseAddress else { return nil }
            for code in UInt16(0)..<128 {
                var dead: UInt32 = 0
                var length = 0
                var text = [UniChar](repeating: 0, count: 4)
                UCKeyTranslate(keyboard, code, UInt16(kUCKeyActionDisplay), 0, UInt32(LMGetKbdType()), OptionBits(kUCKeyTranslateNoDeadKeysBit), &dead, 4, &length, &text)
                if length > 0, String(utf16CodeUnits: text, count: length) == character { return UInt32(code) }
            }
            return nil
        }
    }
}
