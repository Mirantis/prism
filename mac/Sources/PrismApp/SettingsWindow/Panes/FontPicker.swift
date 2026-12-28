import AppKit
import SwiftUI

/// The font families on this Mac. Code offers only those with characters of one width.
struct FontPicker: View {
    let id: String
    let title: String
    let isCode: Bool
    @Binding var family: String
    @State private var families: [String] = []

    var body: some View {
        NamedPicker(id: id, title: title, selection: $family, choices: [("", isCode ? "SF Mono" : "San Francisco")] + shown.map { ($0, $0) })
            .task { families = Self.families(isCode: isCode) }
    }

    /// The chosen family stays in the list when this Mac does not have it.
    private var shown: [String] { family.isEmpty || families.contains(family) ? families : [family] + families }

    private static func families(isCode: Bool) -> [String] {
        let manager = NSFontManager.shared
        guard isCode else { return manager.availableFontFamilies.filter { !$0.hasPrefix(".") } }
        let names = manager.availableFontNames(with: .fixedPitchFontMask) ?? []
        return Set(names.compactMap { NSFont(name: $0, size: 12)?.familyName }).filter { !$0.hasPrefix(".") }.sorted()
    }
}
