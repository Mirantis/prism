import Foundation

/// A value axis with round steps that covers every value and zero.
public struct ChartScale: Equatable, Sendable {
    public let min: Double
    public let max: Double
    /// Axis values from the top down.
    public let ticks: [Double]

    public init(_ values: [Double]) {
        let low = Swift.min(0, values.min() ?? 0), high = Swift.max(0, values.max() ?? 0)
        let rough = (high - low) / 4
        let power = pow(10, floor(log10(rough)))
        let step = [1, 2, 5, 10].map { $0 * power }.first { $0 >= rough } ?? 10 * power
        let bottom = floor(low / step) * step, top = ceil(high / step) * step
        // Values close to the largest number that exists have no round steps.
        guard low < high, step > 0, step.isFinite, (top - bottom).isFinite else { (min, max, ticks) = (0, 1, [1, 0.5, 0]); return }
        (min, max) = (bottom, top)
        // Twelve digits remove what binary fractions add, such as 0.30000000000000004.
        ticks = (0...Int(((top - bottom) / step).rounded())).map { (Double(String(format: "%.12g", top - Double($0) * step)) ?? 0) + 0 }
    }

    /// Where a value is on the axis: 0 at the top and 1 at the bottom.
    func position(_ value: Double) -> Double { (max - value) / (max - min) }

    static func tick(_ value: Double) -> String { value.formatted(.number.notation(.compactName).precision(.significantDigits(1...2))) }
    static func share(_ value: Double) -> String { value.formatted(.percent.precision(.fractionLength(0))) }
    /// Below 1 a value keeps its first digits however small it is, so 0.004 does not read as 0.
    static func value(_ value: Double) -> String {
        abs(value) < 1 ? value.formatted(.number.precision(.significantDigits(1...3))) : value.formatted(.number.precision(.fractionLength(0...2)))
    }
}
