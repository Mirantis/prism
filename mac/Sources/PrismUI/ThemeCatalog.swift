import Foundation

/// The themes that Prism ships and the person's own. `themes.json` is the terminal UI's file.
public struct ThemeCatalog: Sendable {
    private struct File: Decodable {
        struct Entry: Decodable {
            let slug: String
            let name: String
            let light: Bool
            let colors: String
            let palette: String?
        }
        struct Palette: Decodable {
            let background: String
            let foreground: String
            let ansi: [String]
        }
        let themes: [Entry]
        let palettes: [String: Palette]
    }

    private struct Custom: Decodable {
        let name: String?
        let base: String?
        let overrides: [String: String]?
    }

    public let themes: [Theme]
    /// A custom theme's file that could not be read, and why.
    public let problems: [String: String]
    private let aliases: [String: String]

    public init(customThemes directory: URL? = nil) {
        let file = try! JSONDecoder().decode(File.self, from: Data(PackageResources.themes_json))
        var themes: [Theme] = []
        var aliases: [String: String] = [:]
        for entry in file.themes {
            switch entry.colors {
            case "standard": themes.append(entry.light ? .light : .dark)
            case "colorblind": themes.append(Self.colorblind(entry.light, slug: entry.slug))
            case "ansi", "terminal": aliases[entry.slug] = entry.light ? "light" : "dark"
            default:
                guard let name = entry.palette, let palette = file.palettes[name] else { continue }
                themes.append(Self.theme(entry, palette))
            }
        }
        let shipped = themes
        var problems: [String: String] = [:]
        for url in Self.files(in: directory) {
            let slug = url.deletingPathExtension().lastPathComponent
            do {
                let custom = try JSONDecoder().decode(Custom.self, from: Data(contentsOf: url))
                let base = shipped.first { $0.slug == custom.base } ?? .dark
                themes.append(Self.apply(custom, to: base, slug: slug))
            } catch {
                problems[url.lastPathComponent] = "The file is not a theme."
            }
        }
        self.themes = themes
        self.problems = problems
        self.aliases = aliases
    }

    public func themes(light: Bool) -> [Theme] { themes.filter { $0.isLight == light } }

    /// The named theme, or Prism's own when the name is unknown, a terminal's, or for the other appearance.
    public func theme(_ slug: String?, light: Bool) -> Theme {
        let fallback = light ? Theme.light : .dark
        guard let slug else { return fallback }
        return themes.first { $0.slug == (aliases[slug] ?? slug) && $0.isLight == light } ?? fallback
    }

    private static func files(in directory: URL?) -> [URL] {
        guard let directory else { return [] }
        let all = (try? FileManager.default.contentsOfDirectory(at: directory, includingPropertiesForKeys: nil)) ?? []
        return all.filter { $0.pathExtension == "json" }.sorted { $0.lastPathComponent < $1.lastPathComponent }
    }

    private static func theme(_ entry: File.Entry, _ palette: File.Palette) -> Theme {
        var background = RGB(text: palette.background)!
        var foreground = RGB(text: palette.foreground)!
        var ansi = palette.ansi.map { RGB(text: $0)! }
        if entry.colors == "lightOf" {
            foreground = background
            background = background.mixed(.white, 0.94)
            ansi = ansi.map { $0.readable(on: background, toward: .black) }
        }
        let hues = Theme.Hues(accent: ansi[4], other: ansi[5], ok: ansi[2], err: ansi[1], warn: ansi[3], info: ansi[4], code: ansi[6])
        return Theme(slug: entry.slug, name: entry.name, background: background, foreground: foreground, hues: hues)
    }

    private static func colorblind(_ light: Bool, slug: String) -> Theme {
        var theme = light ? Theme.light : .dark
        theme.slug = slug
        theme.name = light ? "Prism Light (colour-blind friendly)" : "Prism Dark (colour-blind friendly)"
        theme.ok = RGB(light ? 0x0072b2 : 0x56b4e9)
        theme.err = RGB(light ? 0xb84a00 : 0xe69f00)
        theme.warn = RGB(light ? 0x806000 : 0xf0e442)
        theme.chart = [0x0072b2, 0xe69f00, 0xcc79a7, 0x56b4e9, 0xd55e00, 0x999933].map { RGB(UInt32($0)) }
        return theme
    }

    private static func apply(_ custom: Custom, to base: Theme, slug: String) -> Theme {
        var theme = base
        theme.slug = slug
        theme.name = custom.name.flatMap { $0.isEmpty ? nil : $0 } ?? slug
        for (token, value) in custom.overrides ?? [:] {
            guard let color = RGB(text: value) else { continue }
            switch token {
            case "accent":
                theme.accent = color
                theme.onFill = color.contrast(with: .white) >= 2.6 ? .white : .black
                theme.fill = color.readable(on: theme.onFill, toward: theme.onFill == .white ? .black : .white)
            case "other": theme.other = color
            case "ok": theme.ok = color
            case "err": theme.err = color
            case "warn": theme.warn = color
            case "info": theme.info = color
            case "code": theme.code = color
            case "dim": theme.secondary = color
            case "faint": theme.faint = color
            case "band": theme.band = color
            case "card": theme.card = color
            case "selected": theme.selected = color
            default: break
            }
        }
        return theme
    }
}
