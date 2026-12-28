import Accessibility
import AppKit
import PrismRuntime
import PrismUI

/// A chart that the agent chose to show. The value under the pointer appears above it.
open class ChartView: NSView, @preconcurrency AXChart {
    public var chart: GeneratedUI.Chart {
        didSet {
            guard oldValue != chart else { return }
            selected = nil
            setAccessibilityLabel(chart.title)
            needsDisplay = true
        }
    }
    /// Read while the chart draws, so AppKit draws it again when an observed theme changes.
    private let theme: () -> Theme
    private var selected: Int? { didSet { if oldValue != selected { needsDisplay = true } } }

    public init(_ chart: GeneratedUI.Chart, theme: @escaping () -> Theme) {
        (self.chart, self.theme) = (chart, theme)
        super.init(frame: .zero)
        wantsLayer = true
        clipsToBounds = true
        layerContentsRedrawPolicy = .duringViewResize
        addTrackingArea(NSTrackingArea(rect: .zero, options: [.mouseMoved, .mouseEnteredAndExited, .activeInKeyWindow, .inVisibleRect], owner: self))
        setAccessibilityElement(true)
        setAccessibilityRole(.group)
        setAccessibilityLabel(chart.title)
    }

    public required init?(coder: NSCoder) { nil }

    open override var isFlipped: Bool { true }

    private var drawing: ChartDrawing { ChartDrawing(chart, theme: theme(), size: bounds.size) }

    open override func draw(_ dirtyRect: NSRect) {
        guard let context = NSGraphicsContext.current?.cgContext, bounds.width > 0 else { return }
        drawing.draw(in: context, selected: selected)
    }

    open override func mouseMoved(with event: NSEvent) { selected = drawing.category(at: convert(event.locationInWindow, from: nil)) }
    open override func mouseExited(with event: NSEvent) { selected = nil }

    // MARK: VoiceOver

    /// One element for each category, with its values.
    open override func accessibilityChildren() -> [Any]? {
        let drawing = drawing
        return chart.categories.indices.map { index in
            let element = NSAccessibilityElement()
            element.setAccessibilityRole(.staticText)
            element.setAccessibilityLabel(chart.categories[index])
            element.setAccessibilityValue(drawing.values(index))
            element.setAccessibilityParent(self)
            let region = drawing.region(of: index)
            element.setAccessibilityFrameInParentSpace(CGRect(x: region.minX, y: bounds.height - region.maxY, width: region.width, height: region.height))
            return element
        }
    }

    /// The chart that VoiceOver plays as sound.
    public var accessibilityChartDescriptor: AXChartDescriptor? {
        get {
            let scale = ChartScale(chart.series.flatMap(\.values))
            return AXChartDescriptor(
                title: chart.title, summary: nil, xAxis: AXCategoricalDataAxisDescriptor(title: chart.xLabel ?? "Category", categoryOrder: chart.categories),
                yAxis: AXNumericDataAxisDescriptor(title: chart.yLabel ?? "Value", range: scale.min...scale.max, gridlinePositions: scale.ticks) { ChartScale.value($0) },
                additionalAxes: [],
                series: chart.series.map { series in
                    AXDataSeriesDescriptor(name: series.name, isContinuous: chart.kind == .line || chart.kind == .area,
                                           dataPoints: zip(chart.categories, series.values).map { AXDataPoint(x: $0, y: $1) })
                })
        }
        set {}
    }
}
