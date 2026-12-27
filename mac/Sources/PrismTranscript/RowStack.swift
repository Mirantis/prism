import Foundation
import PrismText

/// The laid-out rows of a conversation and where each one starts. Heights are exact, so a position in the
/// conversation is a position on the screen.
struct RowStack {
    struct Entry {
        var row: TranscriptRow
        var layout: RowLayout
        var top: CGFloat
        var bottom: CGFloat { top + layout.height }
    }

    private(set) var entries: [Entry] = []
    private var indexes: [String: Int] = [:]
    let topInset: CGFloat = 12
    var height: CGFloat { entries.last?.bottom ?? 0 }

    mutating func set(_ rows: [(TranscriptRow, RowLayout)]) {
        var y = topInset
        entries = rows.map { row, layout in
            defer { y += layout.height }
            return Entry(row: row, layout: layout, top: y)
        }
        indexes = Dictionary(uniqueKeysWithValues: entries.enumerated().map { ($1.row.id, $0) })
    }

    func index(of id: String) -> Int? { indexes[id] }
    func entry(_ id: String) -> Entry? { indexes[id].map { entries[$0] } }

    /// The row at a height, or the nearest one.
    func index(at y: CGFloat) -> Int? {
        guard !entries.isEmpty else { return nil }
        var low = 0
        var high = entries.count - 1
        while low < high {
            let middle = (low + high) / 2
            if entries[middle].bottom <= y { low = middle + 1 } else { high = middle }
        }
        return low
    }

    func indexes(from top: CGFloat, to bottom: CGFloat) -> Range<Int> {
        guard let first = index(at: top), entries[first].top <= bottom, entries[first].bottom >= top else { return 0..<0 }
        var end = first
        while end < entries.count, entries[end].top <= bottom { end += 1 }
        return first..<end
    }
}

/// Lays rows out on every core. A conversation of any length is ready in one pass, so no height is a guess.
enum LayoutPass {
    static func run(_ rows: [TranscriptRow], width: CGFloat, style: TextStyle, measured: [String: CGFloat]) -> [RowLayout] {
        guard rows.count > 3 else { return rows.map { $0.layout(width: width, style: style, measured: measured) } }
        let results = Results(count: rows.count)
        DispatchQueue.concurrentPerform(iterations: rows.count) { index in
            results.set(index, rows[index].layout(width: width, style: style, measured: measured))
        }
        return results.all
    }

    private final class Results: @unchecked Sendable {
        private let storage: UnsafeMutablePointer<RowLayout?>
        private let count: Int
        init(count: Int) {
            self.count = count
            storage = .allocate(capacity: count)
            storage.initialize(repeating: nil, count: count)
        }
        deinit {
            storage.deinitialize(count: count)
            storage.deallocate()
        }
        /// Each index is written once, by one thread.
        func set(_ index: Int, _ layout: RowLayout) { storage[index] = layout }
        var all: [RowLayout] { (0..<count).map { storage[$0]! } }
    }
}
