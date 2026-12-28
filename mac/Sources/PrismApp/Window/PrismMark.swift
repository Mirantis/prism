import SwiftUI

/// Prism's logo, drawn from the shapes and colours of `web/public/prism-logo.svg`.
struct PrismMark: View {
    nonisolated static let polygons: [[(Double, Double)]] = [
        [(16.6807, 12.8477), (14.3613, 17.001), (10.1729, 17.001), (12.4863, 12.8477), (10.1729, 8.70117), (14.3613, 8.70117)],
        [(19, 17.001), (15.2549, 17.001), (17.124, 13.6484)],
        [(3.74512, 17), (0, 17), (1.86914, 13.6484)],
        [(6.73438, 13.248), (11.373, 13.248), (9.27246, 17), (4.63965, 17), (2.31934, 12.8477), (4.41504, 9.10156)],
        [(13.9111, 7.89941), (9.27832, 7.89941), (6.95898, 12.0459), (4.86426, 8.2998), (7.17773, 4.14746), (11.8164, 4.14746)],
        [(11.373, 3.3457), (7.62695, 3.3457), (9.49707, 0)],
    ]
    private static let colors: [(UInt32, Double)] = [(0xE04150, 0), (0xFFA545, 0.225962), (0xE98F46, 0.456731), (0xE03256, 0.658969), (0xB62C7F, 0.816946), (0x5C6CC3, 1)]

    struct Mark: Shape {
        func path(in rect: CGRect) -> Path {
            let scale = min(rect.width / 19, rect.height / 17.001)
            return Path { path in
                for polygon in PrismMark.polygons { path.addLines(polygon.map { CGPoint(x: rect.minX + $0.0 * scale, y: rect.minY + $0.1 * scale) }); path.closeSubpath() }
            }
        }
    }

    var body: some View {
        Mark().fill(LinearGradient(
            stops: Self.colors.map { hex, location in
                .init(color: Color(.sRGB, red: Double(hex >> 16 & 255) / 255, green: Double(hex >> 8 & 255) / 255, blue: Double(hex & 255) / 255), location: location)
            }, startPoint: .init(x: 0.95, y: 0.12), endPoint: .init(x: 0.08, y: 1.03)))
            .accessibilityHidden(true)
    }
}
