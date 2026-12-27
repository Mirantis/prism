import Foundation

/// A caret position in the conversation. The row's id keeps it in place when older messages load.
struct TextPosition: Hashable {
    var row: String
    var index: Int
}

struct TextSelection: Hashable {
    var anchor: TextPosition
    var focus: TextPosition

    /// The part of one row that is selected.
    func range(in index: Int, of stack: RowStack) -> Range<Int>? {
        guard let a = stack.index(of: anchor.row), let b = stack.index(of: focus.row) else { return nil }
        let (first, last) = (a, anchor.index) <= (b, focus.index) ? ((a, anchor.index), (b, focus.index)) : ((b, focus.index), (a, anchor.index))
        guard index >= first.0, index <= last.0 else { return nil }
        let length = stack.entries[index].layout.length
        let lower = index == first.0 ? min(first.1, length) : 0
        let upper = index == last.0 ? min(last.1, length) : length
        return lower < upper ? lower..<upper : nil
    }

    func rows(of stack: RowStack) -> ClosedRange<Int>? {
        guard let a = stack.index(of: anchor.row), let b = stack.index(of: focus.row) else { return nil }
        return min(a, b)...max(a, b)
    }
}
