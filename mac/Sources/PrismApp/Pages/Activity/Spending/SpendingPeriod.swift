import Foundation

/// How long one bar of the chart is.
enum SpendingPeriod: String, CaseIterable, Sendable {
    case day, week, month

    var title: String { rawValue.capitalized }
    /// How many bars the chart has.
    var count: Int { self == .day ? 30 : 12 }
    /// Each how many bars one has a label.
    var labelStep: Int { self == .day ? 5 : self == .week ? 2 : 1 }

    /// The name of the period that starts on a date, `YYYY-MM-DD`.
    func label(_ start: String, isLong: Bool = false) -> String {
        guard let date = try? Date(start, strategy: .iso8601.year().month().day()) else { return start }
        var style = Date.FormatStyle(timeZone: .gmt)
        switch (self, isLong) {
        case (.month, false): style = style.month(.abbreviated)
        case (.month, true): style = style.month(.wide).year()
        case (.day, true): style = style.weekday(.abbreviated).month(.abbreviated).day()
        case (.week, true): return "Week of " + date.formatted(style.month(.wide).day())
        default: style = style.month(.abbreviated).day()
        }
        return date.formatted(style)
    }
}
