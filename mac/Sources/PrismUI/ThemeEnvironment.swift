import SwiftUI

extension EnvironmentValues {
    @Entry public var theme: Theme = .dark
    /// How much the person's text size differs from the standard one.
    @Entry public var textScale: CGFloat = 1
}
