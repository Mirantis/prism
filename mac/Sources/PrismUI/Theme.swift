import CoreGraphics
import Foundation
import PrismText

/// Every colour of the app, light or dark.
public struct Theme: Sendable, Hashable {
    public var slug: String
    public var name: String
    public var isLight: Bool
    public var background: RGB
    public var strong: RGB
    public var body: RGB
    public var secondary: RGB
    public var faint: RGB
    public var accent: RGB
    /// The person's own bubble and the main buttons, dark enough for white text or light enough for black.
    public var fill: RGB
    public var onFill: RGB
    public var other: RGB
    public var ok: RGB
    public var err: RGB
    public var warn: RGB
    public var info: RGB
    public var code: RGB
    public var sidebar: RGB
    public var card: RGB
    public var band: RGB
    public var selected: RGB
    public var border: RGB
    public var chart: [RGB]

    /// The hues that a palette or the Prism colours give. The rest is mixed from them.
    struct Hues {
        var accent: RGB, other: RGB, ok: RGB, err: RGB, warn: RGB, info: RGB, code: RGB
    }

    init(slug: String, name: String, background: RGB, foreground: RGB, hues: Hues, fill: RGB? = nil) {
        self.slug = slug
        self.name = name
        self.background = background
        isLight = background.luminance > 0.35
        let pole = isLight ? RGB.black : RGB.white
        strong = foreground.mixed(pole, 0.35)
        body = foreground.readable(on: background, ratio: 6, toward: pole)
        secondary = background.mixed(foreground, 0.72).readable(on: background, toward: pole)
        faint = background.mixed(foreground, 0.52).readable(on: background, ratio: 3, toward: pole)
        accent = hues.accent
        let fillBase = fill ?? hues.accent
        onFill = fillBase.contrast(with: .white) >= 2.6 ? .white : .black
        self.fill = fillBase.readable(on: onFill, toward: onFill == .white ? .black : .white)
        other = hues.other
        ok = hues.ok
        err = hues.err
        warn = hues.warn
        info = hues.info
        code = hues.code
        let toward = isLight ? RGB(0x201c30) : .white
        sidebar = background.mixed(toward, isLight ? 0.025 : 0.018)
        card = isLight ? background.mixed(.white, 0.7) : background.mixed(toward, 0.045)
        band = background.mixed(toward, isLight ? 0.055 : 0.075)
        selected = background.mixed(toward, isLight ? 0.09 : 0.12)
        border = background.mixed(toward, isLight ? 0.12 : 0.13)
        chart = [hues.info, hues.ok, hues.warn, hues.accent, hues.code, hues.err].reduce(into: []) { if !$0.contains($1) { $0.append($1) } }
    }

    public func ink(_ role: InkRole) -> RGB {
        switch role {
        case .body, .code: body
        case .strong: strong
        case .secondary, .comment: secondary
        case .faint: faint
        case .link, .accent: accent
        case .onAccent: onFill
        case .ok, .string: ok
        case .err: err
        case .warn, .number: warn
        case .info: info
        case .keyword: isLight ? info : other
        }
    }

    /// The theme with the stronger lines and text that Increase Contrast asks for.
    public func withMoreContrast() -> Theme {
        var theme = self
        let pole = isLight ? RGB.black : .white
        theme.body = strong.mixed(pole, 0.5)
        theme.strong = pole
        theme.secondary = secondary.readable(on: background, ratio: 7, toward: pole)
        theme.faint = faint.readable(on: background, ratio: 4.5, toward: pole)
        theme.accent = accent.readable(on: background, ratio: 7, toward: pole)
        theme.border = background.mixed(pole, 0.5)
        return theme
    }

    public static let dark: Theme = {
        var theme = Theme(
            slug: "dark", name: "Prism Dark", background: RGB(0x1b1a1c), foreground: RGB(0xd3d5d8),
            hues: Hues(accent: RGB(0x5aa9e6), other: RGB(0xc792ea), ok: RGB(0x5cc689), err: RGB(0xf0705f), warn: RGB(0xf2a93b),
                       info: RGB(0x3d90ce), code: RGB(0x2fb5a7)),
            fill: RGB(0x3080b8))
        theme.chart = [0x3d90ce, 0x4caf50, 0xff9800, 0xb04fc4, 0x1aa899, 0xce5a50].map { RGB(UInt32($0)) }
        return theme
    }()

    public static let light: Theme = {
        var theme = Theme(
            slug: "light", name: "Prism Light", background: RGB(0xf8f8f9), foreground: RGB(0x3a3c3f),
            hues: Hues(accent: RGB(0x2b74a8), other: RGB(0x8a3ba0), ok: RGB(0x2c7d30), err: RGB(0xb5322c), warn: RGB(0x9a5c00),
                       info: RGB(0x2b74a8), code: RGB(0x00766b)),
            fill: RGB(0x2f7ab0))
        theme.chart = [0x3080b8, 0x3f9443, 0xd07c00, 0x9c27b0, 0x00897b, 0xce3933].map { RGB(UInt32($0)) }
        return theme
    }()
}
