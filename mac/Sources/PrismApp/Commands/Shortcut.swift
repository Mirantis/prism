import AppKit

/// A key with its modifiers. Settings hold it as text, such as `cmd+shift+n`.
struct Shortcut: Hashable, Sendable {
    var key: String
    var modifiers: NSEvent.ModifierFlags

    private static let names: [(String, NSEvent.ModifierFlags, String)] = [
        ("ctrl", .control, "⌃"), ("opt", .option, "⌥"), ("shift", .shift, "⇧"), ("cmd", .command, "⌘"),
    ]
    private static let special: [(name: String, key: String, symbol: String, code: UInt16)] = [
        ("return", "\r", "↩", 36), ("tab", "\t", "⇥", 48), ("space", " ", "Space", 49), ("escape", "\u{1b}", "⎋", 53),
        ("delete", "\u{8}", "⌫", 51), ("up", "\u{F700}", "↑", 126), ("down", "\u{F701}", "↓", 125), ("left", "\u{F702}", "←", 123), ("right", "\u{F703}", "→", 124),
    ]

    init(_ key: String, _ modifiers: NSEvent.ModifierFlags = .command) {
        self.key = key
        self.modifiers = modifiers
    }

    init?(text: String) {
        var parts = text.lowercased().split(separator: "+", omittingEmptySubsequences: false).map(String.init)
        if text.hasSuffix("++") { parts = parts.dropLast(2) + ["+"] }
        guard let last = parts.popLast(), !last.isEmpty else { return nil }
        modifiers = []
        for part in parts {
            guard let name = Self.names.first(where: { $0.0 == part }) else { return nil }
            modifiers.insert(name.1)
        }
        guard let key = Self.special.first(where: { $0.name == last })?.key ?? (last.count == 1 ? last : nil) else { return nil }
        self.key = key
    }

    /// The shortcut that a key press makes, or `nil` for a modifier alone.
    init?(event: NSEvent) {
        let special = Self.special.first { $0.code == event.keyCode }
        guard let key = special?.key ?? event.charactersIgnoringModifiers?.lowercased(), !key.isEmpty else { return nil }
        self.key = key
        modifiers = event.modifierFlags.intersection([.command, .shift, .option, .control])
    }

    var text: String {
        let key = Self.special.first { $0.key == key }?.name ?? key
        return (Self.names.filter { modifiers.contains($0.1) }.map(\.0) + [key]).joined(separator: "+")
    }

    /// As menus show it.
    var symbols: String {
        let key = Self.special.first { $0.key == key }?.symbol ?? key.uppercased()
        return Self.names.filter { modifiers.contains($0.1) }.map(\.2).joined() + key
    }

    var keyCode: UInt16? { Self.special.first { $0.key == key }?.code }

    static func == (a: Shortcut, b: Shortcut) -> Bool { a.key == b.key && a.modifiers == b.modifiers }
    func hash(into hasher: inout Hasher) {
        hasher.combine(key)
        hasher.combine(modifiers.rawValue)
    }
}
