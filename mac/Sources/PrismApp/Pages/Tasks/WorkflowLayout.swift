import CoreGraphics
import PrismRuntime

/// The place of every step and link of a workflow: one column, breadth first from the start, with the end below.
/// The web UI places them the same way (`web/src/lib/workflow-layout.ts`).
struct WorkflowLayout {
    struct Node: Identifiable {
        let step: Workflow.Step
        let frame: CGRect
        var id: String { step.id }
    }

    struct Edge {
        let from: String, to: String
        /// A code step with next steps can also end the run.
        let isOptional: Bool
        /// The corners of the line, from the first step to the arrow's tip.
        let points: [CGPoint]
    }

    /// No step has this id.
    static let endID = "end"
    static let node = CGSize(width: 224, height: 56)
    private static let endSize = CGSize(width: 64, height: 28)
    private static let rowGap: CGFloat = 36, laneGap: CGFloat = 14, padding: CGFloat = 12
    /// Room above the first row for the start mark.
    private static let startHeight: CGFloat = 28
    /// How far from a box's middle a side link leaves it, and how far the other way one enters.
    private static let port: CGFloat = 8

    let size: CGSize
    let nodes: [Node]
    let edges: [Edge]
    /// The middle of the start mark.
    let start: CGPoint
    let end: CGRect

    init(_ workflow: Workflow) {
        let steps = Self.ordered(workflow)
        let last = steps.count
        let rows = Dictionary(uniqueKeysWithValues: steps.enumerated().map { ($1.id, $0) } + [(Self.endID, last)])
        var links: [Link] = []
        for (row, step) in steps.enumerated() {
            links += (step.next.isEmpty ? [Self.endID] : step.next).compactMap { id in rows[id].map { Link(from: row, to: $0, fromID: step.id, toID: id, isOptional: false) } }
            if step.kind == "code", !step.next.isEmpty { links.append(Link(from: row, to: last, fromID: step.id, toID: Self.endID, isOptional: true)) }
        }
        let left = Self.lanes(links.filter(\.isLoop)), right = Self.lanes(links.filter(\.isForward))
        let minX = Self.padding + CGFloat(left.count) * Self.laneGap, maxX = minX + Self.node.width, midX = minX + Self.node.width / 2
        func top(_ row: Int) -> CGFloat { Self.padding + Self.startHeight + CGFloat(row) * (Self.node.height + Self.rowGap) }
        let end = CGRect(origin: CGPoint(x: midX - Self.endSize.width / 2, y: top(last)), size: Self.endSize)

        edges = links.map { link in
            let from = top(link.from) + Self.node.height / 2
            let points: [CGPoint]
            if link.isForward {
                let x = maxX + Self.laneGap * CGFloat(Self.lane(of: link, in: right) + 1)
                let entry = link.to == last ? CGPoint(x: end.maxX, y: end.midY) : CGPoint(x: maxX, y: top(link.to) + Self.node.height / 2 + Self.port)
                points = [CGPoint(x: maxX, y: from - Self.port), CGPoint(x: x, y: from - Self.port), CGPoint(x: x, y: entry.y), entry]
            } else if link.isLoop {
                let x = minX - Self.laneGap * CGFloat(Self.lane(of: link, in: left) + 1), to = top(link.to) + Self.node.height / 2 + Self.port
                points = [CGPoint(x: minX, y: from - Self.port), CGPoint(x: x, y: from - Self.port), CGPoint(x: x, y: to), CGPoint(x: minX, y: to)]
            } else {
                points = [CGPoint(x: midX, y: top(link.from) + Self.node.height), CGPoint(x: midX, y: top(link.to))]
            }
            return Edge(from: link.fromID, to: link.toID, isOptional: link.isOptional, points: points)
        }
        nodes = steps.enumerated().map { Node(step: $1, frame: CGRect(origin: CGPoint(x: minX, y: top($0)), size: Self.node)) }
        size = CGSize(width: maxX + CGFloat(right.count) * Self.laneGap + Self.padding, height: end.maxY + Self.padding)
        start = CGPoint(x: midX, y: Self.padding + 4)
        self.end = end
    }

    /// Breadth first from the start, so a step comes after the ones before it.
    private static func ordered(_ workflow: Workflow) -> [Workflow.Step] {
        let steps = Dictionary(workflow.steps.map { ($0.id, $0) }) { a, _ in a }
        var queue = [workflow.start], seen = Set(queue), result: [Workflow.Step] = []
        while !queue.isEmpty {
            guard let step = steps[queue.removeFirst()] else { continue }
            result.append(step)
            queue += step.next.filter { seen.insert($0).inserted }
        }
        return result
    }

    private struct Link: Hashable {
        let from: Int, to: Int
        let fromID: String, toID: String
        let isOptional: Bool
        /// Goes around the left side, back to the same or an earlier row.
        var isLoop: Bool { to <= from }
        /// Goes around the right side, past the next row.
        var isForward: Bool { to > from + 1 }
        var rows: ClosedRange<Int> { min(from, to)...max(from, to) }
    }

    /// Gives each side link the innermost lane whose rows it shares with no other link.
    private static func lanes(_ links: [Link]) -> [[Link]] {
        let sorted = links.enumerated().sorted { a, b in
            (a.element.rows.count, a.element.rows.lowerBound, a.offset) < (b.element.rows.count, b.element.rows.lowerBound, b.offset)
        }
        return sorted.map(\.element).reduce(into: []) { lanes, link in
            if let free = lanes.firstIndex(where: { $0.allSatisfy { !$0.rows.overlaps(link.rows) } }) { lanes[free].append(link) } else { lanes.append([link]) }
        }
    }

    private static func lane(of link: Link, in lanes: [[Link]]) -> Int { lanes.firstIndex { $0.contains(link) } ?? 0 }
}
