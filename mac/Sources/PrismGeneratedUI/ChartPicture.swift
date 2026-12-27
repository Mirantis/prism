import AppKit
import PrismRuntime
import PrismUI

/// A chart as a PNG file, in the colours of the theme and at twice the size on screen.
@MainActor
public enum ChartPicture {
    public static func png(_ chart: GeneratedUI.Chart, theme: Theme) -> Data? {
        let size = CGSize(width: 720, height: 380), margin: CGFloat = 28
        let width = Int(size.width + margin * 2) * 2, height = Int(size.height + margin * 2) * 2
        guard let space = CGColorSpace(name: CGColorSpace.sRGB),
              let context = CGContext(data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: 0, space: space, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
        else { return nil }
        context.setFillColor(theme.background.cgColor)
        context.fill(CGRect(x: 0, y: 0, width: width, height: height))
        context.translateBy(x: 0, y: CGFloat(height))
        context.scaleBy(x: 2, y: -2)
        context.translateBy(x: margin, y: margin)
        ChartDrawing(chart, theme: theme, size: size).draw(in: context)
        return context.makeImage().flatMap { NSBitmapImageRep(cgImage: $0).representation(using: .png, properties: [:]) }
    }

    /// The chart's title as a file's name.
    public nonisolated static func fileName(_ chart: GeneratedUI.Chart) -> String {
        let name = chart.title.components(separatedBy: CharacterSet(charactersIn: "/:\\").union(.newlines)).joined(separator: "-").trimmingCharacters(in: .whitespaces)
        return (name.isEmpty ? "Chart" : String(name.prefix(80))) + ".png"
    }
}
