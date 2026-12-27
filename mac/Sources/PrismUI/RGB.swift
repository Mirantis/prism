import AppKit
import SwiftUI

public struct RGB: Sendable, Hashable {
    public var red: Double, green: Double, blue: Double

    public init(_ red: Double, _ green: Double, _ blue: Double) {
        self.red = red
        self.green = green
        self.blue = blue
    }

    public init(_ hex: UInt32) {
        self.init(Double(hex >> 16 & 255) / 255, Double(hex >> 8 & 255) / 255, Double(hex & 255) / 255)
    }

    /// `#rrggbb`, `#rgb`, `ansi256(n)` or `ansi:<name>`, the forms that a custom theme uses.
    public init?(text: String, ansi: [RGB] = RGB.standardANSI) {
        let text = text.trimmingCharacters(in: .whitespaces)
        if text.hasPrefix("#") {
            var digits = String(text.dropFirst())
            if digits.count == 3 { digits = digits.map { "\($0)\($0)" }.joined() }
            guard digits.count == 6, let value = UInt32(digits, radix: 16) else { return nil }
            self.init(value)
        } else if text.hasPrefix("ansi256("), text.hasSuffix(")"), let index = UInt8(text.dropFirst(8).dropLast()) {
            self = RGB.palette(Int(index), ansi: ansi)
        } else if text.hasPrefix("ansi:") {
            let name = text.dropFirst(5)
            let isBright = name.hasSuffix("Bright")
            let names = ["black", "red", "green", "yellow", "blue", "magenta", "cyan", "white"]
            guard let index = names.firstIndex(of: String(isBright ? name.dropLast(6) : name)) else { return nil }
            self = ansi[index + (isBright ? 8 : 0)]
        } else {
            return nil
        }
    }

    private static func palette(_ index: Int, ansi: [RGB]) -> RGB {
        if index < 16 { return ansi[index] }
        if index >= 232 {
            let level = Double(8 + (index - 232) * 10) / 255
            return RGB(level, level, level)
        }
        func level(_ step: Int) -> Double { step == 0 ? 0 : Double(55 + step * 40) / 255 }
        let cube = index - 16
        return RGB(level(cube / 36), level(cube / 6 % 6), level(cube % 6))
    }

    /// The terminal's usual 16 colours, for a custom theme that names one.
    public static let standardANSI: [RGB] = [
        0x000000, 0xcd3131, 0x0dbc79, 0xe5e510, 0x2472c8, 0xbc3fbc, 0x11a8cd, 0xe5e5e5,
        0x666666, 0xf14c4c, 0x23d18b, 0xf5f543, 0x3b8eea, 0xd670d6, 0x29b8db, 0xffffff,
    ].map { RGB(UInt32($0)) }

    /// This colour with a share of another one.
    public func mixed(_ other: RGB, _ share: Double) -> RGB {
        RGB(red + (other.red - red) * share, green + (other.green - green) * share, blue + (other.blue - blue) * share)
    }

    /// The WCAG relative luminance.
    public var luminance: Double {
        func linear(_ value: Double) -> Double { value <= 0.03928 ? value / 12.92 : pow((value + 0.055) / 1.055, 2.4) }
        return 0.2126 * linear(red) + 0.7152 * linear(green) + 0.0722 * linear(blue)
    }

    public func contrast(with other: RGB) -> Double {
        let (a, b) = (luminance, other.luminance)
        return (max(a, b) + 0.05) / (min(a, b) + 0.05)
    }

    /// This colour moved toward `target` in steps until it reads on `background`.
    public func readable(on background: RGB, ratio: Double = 4.5, toward target: RGB) -> RGB {
        for step in 0...20 {
            let color = mixed(target, Double(step) / 20)
            if color.contrast(with: background) >= ratio { return color }
        }
        return target
    }

    public var cgColor: CGColor { CGColor(srgbRed: red, green: green, blue: blue, alpha: 1) }
    public var nsColor: NSColor { NSColor(srgbRed: red, green: green, blue: blue, alpha: 1) }
    public var color: Color { Color(.sRGB, red: red, green: green, blue: blue) }

    public static let white = RGB(1, 1, 1)
    public static let black = RGB(0, 0, 0)
}
