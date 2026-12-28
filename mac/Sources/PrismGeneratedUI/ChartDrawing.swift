import AppKit
import PrismRuntime
import PrismUI

/// Draws a chart into a context whose origin is at the top left. Swift Charts needs more than a scroll frame's
/// time to lay out one chart.
@MainActor
struct ChartDrawing {
    let chart: GeneratedUI.Chart
    let theme: Theme
    let size: CGSize

    private let scale: ChartScale
    /// Where the bars, lines or pie are.
    let plot: CGRect
    private let total: Double
    private let secondary: CGColor
    private let ticks: [ChartLabel]

    private static let line: CGFloat = 16

    init(_ chart: GeneratedUI.Chart, theme: Theme, size: CGSize) {
        (self.chart, self.theme, self.size) = (chart, theme, size)
        let secondary = theme.secondary.cgColor
        self.secondary = secondary
        scale = ChartScale(chart.series.flatMap(\.values))
        total = chart.series.first?.values.reduce(0) { $0 + max($1, 0) } ?? 0
        var area = CGRect(x: 0, y: 28, width: size.width, height: max(size.height - 28, 1))
        ticks = chart.kind == .pie ? [] : scale.ticks.map { ChartLabel(ChartScale.tick($0), secondary) }
        if chart.kind == .pie {
            let side = min(area.height - 4, size.width * 0.45)
            plot = CGRect(x: 2, y: area.minY + (area.height - side) / 2, width: side, height: side)
            return
        }
        if chart.series.count > 1 { area.size.height -= Self.line + 6 }
        if chart.xLabel != nil { area.size.height -= Self.line }
        if chart.yLabel != nil { area.origin.y += Self.line; area.size.height -= Self.line }
        let left = (ticks.map(\.width).max() ?? 0) + 8
        plot = CGRect(x: left, y: area.minY + 6, width: max(size.width - left, 1), height: max(area.height - Self.line - 10, 1))
    }

    // MARK: Drawing

    func draw(in context: CGContext, selected: Int? = nil) {
        var room = size.width
        if let selected {
            let text = ChartLabel(reading(selected), ChartLabel.reading, secondary, room: size.width * 0.7)
            text.draw(context, size.width - text.width, 1)
            room -= text.width + 8
        }
        ChartLabel(chart.title, ChartLabel.title, theme.strong.cgColor, room: room).draw(context, 0, 0)
        if chart.kind == .pie { return drawPie(context, selected) }
        drawAxes(context)
        switch chart.kind {
        case .line, .area: drawLines(context, selected)
        case .bar, .pie: drawBars(context, selected)
        }
        if chart.series.count > 1 { drawLegend(context) }
    }

    private func drawAxes(_ context: CGContext) {
        if let name = chart.yLabel { ChartLabel(name, secondary).draw(context, 0, plot.minY - Self.line - 6) }
        let border = theme.border.cgColor
        for (tick, label) in zip(scale.ticks, ticks) {
            let y = plot.minY + plot.height * scale.position(tick)
            // Drawing a label changes the colour.
            context.setFillColor(border)
            context.fill(CGRect(x: plot.minX, y: (y * 2).rounded() / 2 - 0.25, width: plot.width, height: 0.5))
            label.draw(context, plot.minX - 8 - label.width, y - 7)
        }
        // The labels that fit, at equal distances.
        let longest = chart.categories.max { $0.count < $1.count } ?? ""
        let every = max(1, Int(ceil((min(ChartLabel(longest, secondary).width, 90) + 8) / band)))
        for index in stride(from: 0, to: chart.categories.count, by: every) {
            let label = ChartLabel(chart.categories[index], secondary, room: max(band * CGFloat(every) - 6, 12))
            label.draw(context, min(max(center(index) - label.width / 2, 0), size.width - label.width), plot.maxY + 4)
        }
        if let name = chart.xLabel {
            let label = ChartLabel(name, secondary, room: plot.width)
            label.draw(context, plot.midX - label.width / 2, plot.maxY + 4 + Self.line)
        }
    }

    private func drawBars(_ context: CGContext, _ selected: Int?) {
        let group = band * (band > 6 ? 0.72 : 0.9)
        let gap: CGFloat = chart.series.count > 1 && group / CGFloat(chart.series.count) > 6 ? 2 : 0
        let width = min((group - gap * CGFloat(chart.series.count - 1)) / CGFloat(chart.series.count), 48)
        let zero = plot.minY + plot.height * scale.position(0)
        let whole = width * CGFloat(chart.series.count) + gap * CGFloat(chart.series.count - 1)
        for (order, series) in chart.series.enumerated() {
            for (index, value) in series.values.enumerated() where value != 0 {
                let y = plot.minY + plot.height * scale.position(value)
                let bar = CGRect(x: center(index) - whole / 2 + CGFloat(order) * (width + gap), y: min(y, zero), width: width, height: max(abs(y - zero), 1))
                context.setFillColor(color(order, selected == nil || selected == index ? 1 : 0.45))
                let radius = min(3, width / 2, bar.height)
                // Only the end with the value is round.
                let end = value > 0 ? bar.minY : bar.maxY
                context.move(to: CGPoint(x: bar.minX, y: zero))
                context.addArc(tangent1End: CGPoint(x: bar.minX, y: end), tangent2End: CGPoint(x: bar.midX, y: end), radius: radius)
                context.addArc(tangent1End: CGPoint(x: bar.maxX, y: end), tangent2End: CGPoint(x: bar.maxX, y: zero), radius: radius)
                context.addLine(to: CGPoint(x: bar.maxX, y: zero))
                context.closePath()
                context.fillPath()
            }
        }
    }

    private func drawLines(_ context: CGContext, _ selected: Int?) {
        let zero = plot.minY + plot.height * scale.position(0)
        if let selected {
            context.setFillColor(theme.faint.cgColor)
            context.fill(CGRect(x: center(selected) - 0.5, y: plot.minY, width: 1, height: plot.height))
        }
        for (order, series) in chart.series.enumerated() {
            let points = series.values.enumerated().map { CGPoint(x: center($0), y: plot.minY + plot.height * scale.position($1)) }
            guard let first = points.first, let last = points.last else { continue }
            let path = Self.smooth(points)
            if chart.kind == .area {
                let area = CGMutablePath()
                area.addPath(path)
                area.addLine(to: CGPoint(x: last.x, y: zero))
                area.addLine(to: CGPoint(x: first.x, y: zero))
                area.closeSubpath()
                context.addPath(area)
                context.setFillColor(color(order, 0.18))
                context.fillPath()
            }
            context.addPath(path)
            context.setStrokeColor(color(order))
            context.setLineWidth(2)
            context.setLineJoin(.round)
            context.setLineCap(.round)
            context.strokePath()
            context.setFillColor(color(order))
            for (index, point) in points.enumerated() where index == selected || points.count == 1 || (chart.kind == .line && band > 10) {
                let radius: CGFloat = index == selected ? 4.5 : 2.5
                context.fillEllipse(in: CGRect(x: point.x - radius, y: point.y - radius, width: radius * 2, height: radius * 2))
            }
        }
    }

    private func drawPie(_ context: CGContext, _ selected: Int?) {
        for (index, slice) in slices.enumerated() where slice.upperBound > slice.lowerBound {
            let middle = CGPoint(x: plot.midX, y: plot.midY), outer = plot.width / 2, inner = outer * 0.6
            // The gap between slices is as wide inside as outside.
            let isWhole = slice.upperBound - slice.lowerBound > 0.999
            let turn = { (share: Double) in CGFloat(share * 2 * .pi - .pi / 2) }
            let (start, end) = (turn(slice.lowerBound), turn(slice.upperBound))
            let (far, near) = isWhole ? (0, 0) : (min(0.75 / outer, (end - start) / 2), min(0.75 / inner, (end - start) / 2))
            context.addArc(center: middle, radius: outer, startAngle: start + far, endAngle: end - far, clockwise: false)
            context.addArc(center: middle, radius: inner, startAngle: end - near, endAngle: start + near, clockwise: true)
            context.closePath()
            context.setFillColor(color(index, selected == nil || selected == index ? 1 : 0.45))
            context.fillPath()
        }
        let height: CGFloat = 20, left = plot.maxX + 24
        let fits = max(1, Int((size.height - 28) / height))
        let shown = chart.categories.count > fits ? fits - 1 : chart.categories.count
        var y = plot.midY - CGFloat(min(chart.categories.count, fits)) * height / 2
        for index in 0..<shown {
            drawKey(context, index, chart.categories[index], detail: detail(index), at: CGPoint(x: left, y: y), width: size.width - left)
            y += height
        }
        if shown < chart.categories.count { ChartLabel("\(chart.categories.count - shown) more", secondary).draw(context, left + 14, y) }
    }

    private func drawLegend(_ context: CGContext) {
        var x: CGFloat = 0
        for (index, series) in chart.series.enumerated() where x < size.width - 30 {
            x += drawKey(context, index, series.name, at: CGPoint(x: x, y: size.height - Self.line), width: size.width - x) + 14
        }
    }

    @discardableResult
    private func drawKey(_ context: CGContext, _ index: Int, _ name: String, detail: String = "", at point: CGPoint, width: CGFloat) -> CGFloat {
        context.setFillColor(color(index))
        context.fillEllipse(in: CGRect(x: point.x, y: point.y + 3.5, width: 8, height: 8))
        let values = ChartLabel(detail, secondary)
        let label = ChartLabel(name, detail.isEmpty ? secondary : theme.body.cgColor, room: max(width - 14 - (detail.isEmpty ? 0 : values.width + 8), 1))
        label.draw(context, point.x + 14, point.y + 1)
        if !detail.isEmpty { values.draw(context, point.x + 14 + label.width + 8, point.y + 1) }
        return 14 + label.width
    }

    // MARK: Reading

    /// The category under a point.
    func category(at point: CGPoint) -> Int? {
        guard chart.kind == .pie else {
            guard plot.insetBy(dx: 0, dy: -6).contains(point) else { return nil }
            return min(Int((point.x - plot.minX) / band), chart.categories.count - 1)
        }
        let x = point.x - plot.midX, y = point.y - plot.midY, distance = hypot(x, y)
        guard distance <= plot.width / 2, distance >= plot.width * 0.3 else { return nil }
        let turn = (atan2(y, x) / (2 * .pi) + 1.25).truncatingRemainder(dividingBy: 1)
        return slices.firstIndex { $0.contains(turn) && $0.upperBound > $0.lowerBound }
    }

    /// The part of the chart that shows a category.
    func region(of category: Int) -> CGRect {
        chart.kind == .pie ? plot : CGRect(x: plot.minX + band * CGFloat(category), y: plot.minY, width: band, height: plot.height)
    }

    func reading(_ category: Int) -> String { chart.categories[category] + ": " + values(category) }

    func values(_ category: Int) -> String {
        if chart.kind == .pie { return detail(category) }
        return chart.series.map { (chart.series.count > 1 ? $0.name + " " : "") + ChartScale.value($0.values[category]) }.joined(separator: ", ")
    }

    private func detail(_ index: Int) -> String {
        let value = chart.series[0].values[index]
        return ChartScale.value(value) + " · " + ChartScale.share(total > 0 ? max(value, 0) / total : 0)
    }

    // MARK: Parts

    private var band: CGFloat { plot.width / CGFloat(max(chart.categories.count, 1)) }
    private func center(_ index: Int) -> CGFloat { plot.minX + band * (CGFloat(index) + 0.5) }

    /// Each slice as a share of the turn.
    private var slices: [ClosedRange<Double>] {
        var start = 0.0
        return chart.series[0].values.map { value in
            let end = start + (total > 0 ? max(value, 0) / total : 0)
            defer { start = end }
            return start...end
        }
    }

    private func color(_ index: Int, _ opacity: CGFloat = 1) -> CGColor {
        let color = theme.chart[index % theme.chart.count].cgColor
        return opacity == 1 ? color : color.copy(alpha: opacity) ?? color
    }

    /// A curve through every point that never goes above or below its neighbours.
    static func smooth(_ points: [CGPoint]) -> CGPath {
        let path = CGMutablePath()
        guard let first = points.first else { return path }
        path.move(to: first)
        guard points.count > 1 else { return path }
        let slopes = zip(points, points.dropFirst()).map { ($1.y - $0.y) / max($1.x - $0.x, 0.001) }
        var tangents = [slopes[0]]
        for (before, after) in zip(slopes, slopes.dropFirst()) { tangents.append(before * after <= 0 ? 0 : 2 * before * after / (before + after)) }
        tangents.append(slopes[slopes.count - 1])
        for index in 1..<points.count {
            let (from, to) = (points[index - 1], points[index])
            let third = (to.x - from.x) / 3
            path.addCurve(to: to, control1: CGPoint(x: from.x + third, y: from.y + tangents[index - 1] * third),
                          control2: CGPoint(x: to.x - third, y: to.y - tangents[index] * third))
        }
        return path
    }
}
