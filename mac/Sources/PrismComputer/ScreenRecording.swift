import Foundation

/// The pictures of a screen recording that are worth keeping: the ones where the screen changed.
public struct ScreenRecording: Sendable {
    public struct Picture: Sendable, Equatable {
        public let jpeg: Data
        /// Milliseconds from the start.
        public let at: Int
        /// A tiny grey copy, which the next picture is compared with.
        let grey: [UInt8]
    }

    static let greySize = (width: 32, height: 18)
    /// The runtime takes no more than this.
    static let most = 24
    /// A change this small is still a menu that opens in a corner.
    private static let threshold = 0.012
    public static let longest = Duration.seconds(300)

    public private(set) var pictures: [Picture] = []

    /// Keeps the picture when the screen changed. `jpeg` runs only then.
    mutating func take(_ grey: [UInt8], at: Int, jpeg: () -> Data?) {
        if let last = pictures.last, Self.difference(last.grey, grey) < Self.threshold { return }
        guard let data = jpeg() else { return }
        pictures.append(Picture(jpeg: data, at: at, grey: grey))
        if pictures.count > Self.most { dropOne() }
    }

    /// Drops the picture whose neighbours are most alike. The first and the last one stay.
    private mutating func dropOne() {
        let spreads = pictures.indices.dropFirst().dropLast().map { ($0, Self.difference(pictures[$0 - 1].grey, pictures[$0 + 1].grey)) }
        if let least = spreads.min(by: { $0.1 < $1.1 }) { pictures.remove(at: least.0) }
    }

    /// The mean difference of two grey copies, from 0 to 1.
    static func difference(_ a: [UInt8], _ b: [UInt8]) -> Double {
        guard !a.isEmpty, a.count == b.count else { return 1 }
        return Double(zip(a, b).reduce(0) { $0 + abs(Int($1.0) - Int($1.1)) }) / Double(a.count * 255)
    }
}
