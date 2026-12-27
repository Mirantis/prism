import PrismRuntime
import PrismUI
import SwiftUI

/// A workflow from top to bottom: a button for each step, an arrow for each link, and the end below.
struct WorkflowGraph: View {
    let layout: WorkflowLayout
    @Binding var selected: String
    @Environment(\.theme) private var theme

    var body: some View {
        ZStack(alignment: .topLeading) {
            Canvas { context, _ in draw(context) }.accessibilityHidden(true)
            ForEach(layout.nodes) { node in
                button(node.step).frame(width: node.frame.width, height: node.frame.height).offset(x: node.frame.minX, y: node.frame.minY)
            }
            Text("End").font(.caption.weight(.medium)).foregroundStyle(theme.body.color)
                .frame(width: layout.end.width, height: layout.end.height)
                .background(theme.band.color, in: .capsule)
                .overlay { Capsule().stroke(theme.border.color) }
                .offset(x: layout.end.minX, y: layout.end.minY)
        }
        .frame(width: layout.size.width, height: layout.size.height, alignment: .topLeading)
    }

    private func button(_ step: Workflow.Step) -> some View {
        let isSelected = step.id == selected
        return PressButton("step:" + step.id, step.name, value: isSelected ? "selected" : nil) { selected = step.id } content: {
            VStack(alignment: .leading, spacing: 4) {
                HStack(spacing: 8) {
                    Text(step.name).fontWeight(.medium).foregroundStyle(theme.strong.color).lineLimit(1)
                    Spacer(minLength: 0)
                    if step.id == layout.nodes.first?.id {
                        Text("Start").font(.caption2.weight(.medium)).foregroundStyle(theme.secondary.color).padding(.horizontal, 6).padding(.vertical, 1).background(theme.selected.color, in: .capsule)
                    }
                }
                HStack(spacing: 6) {
                    Image(systemName: step.kind == "code" ? "curlybraces" : "sparkles").frame(width: 14)
                    Text(step.kindTitle)
                }
                .font(.caption).foregroundStyle(theme.secondary.color)
            }
            .padding(.horizontal, 12)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .leading)
            .background { RoundedRectangle(cornerRadius: 12).fill(isSelected ? theme.accent.color.opacity(0.15) : .clear).background(theme.card.color, in: .rect(cornerRadius: 12)) }
            .overlay { RoundedRectangle(cornerRadius: 12).stroke(isSelected ? theme.accent.color : theme.border.color, lineWidth: isSelected ? 1.5 : 1) }
            .contentShape(.rect(cornerRadius: 12))
        }
        .buttonStyle(.plain)
        .help(step.name)
        .accessibilityLabel("\(step.name), \(step.kindTitle) step")
        .accessibilityAddTraits(isSelected ? .isSelected : [])
    }

    private func draw(_ context: GraphicsContext) {
        let ink = GraphicsContext.Shading.color(theme.secondary.color)
        context.fill(Path(ellipseIn: CGRect(x: layout.start.x - 4, y: layout.start.y - 4, width: 8, height: 8)), with: ink)
        if let first = layout.nodes.first {
            arrow([CGPoint(x: layout.start.x, y: layout.start.y + 4), CGPoint(x: layout.start.x, y: first.frame.minY)], isOptional: false, context, ink)
        }
        for edge in layout.edges { arrow(edge.points, isOptional: edge.isOptional, context, ink) }
    }

    /// A line with round corners and a head at its last point.
    private func arrow(_ points: [CGPoint], isOptional: Bool, _ context: GraphicsContext, _ ink: GraphicsContext.Shading) {
        let tip = points[points.count - 1], before = points[points.count - 2]
        let length = hypot(tip.x - before.x, tip.y - before.y)
        let along = CGVector(dx: (tip.x - before.x) / length, dy: (tip.y - before.y) / length)
        let neck = CGPoint(x: tip.x - along.dx * 7, y: tip.y - along.dy * 7)
        var line = Path()
        line.move(to: points[0])
        for (corner, next) in zip(points.dropFirst().dropLast(), points.dropFirst(2)) { line.addArc(tangent1End: corner, tangent2End: next, radius: 6) }
        line.addLine(to: neck)
        context.stroke(line, with: ink, style: StrokeStyle(lineWidth: 1.5, dash: isOptional ? [4, 3] : []))
        var head = Path()
        head.addLines([tip, CGPoint(x: neck.x - along.dy * 3.5, y: neck.y + along.dx * 3.5), CGPoint(x: neck.x + along.dy * 3.5, y: neck.y - along.dx * 3.5)])
        head.closeSubpath()
        context.fill(head, with: ink)
    }
}

extension Workflow.Step {
    var kindTitle: String { kind == "code" ? "Code" : "Agent" }
}
