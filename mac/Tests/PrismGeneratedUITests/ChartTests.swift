import AppKit
import Foundation
import PrismRuntime
@testable import PrismGeneratedUI
import PrismUI
import Testing

@MainActor
@Suite struct ChartTests {
    private func chart(_ kind: String, categories: [String] = ["Mon", "Tue", "Wed"], _ series: [String: [Double]] = ["Production": [4, 0, -2], "Staging": [9, 12, 8]]) throws -> GeneratedUI.Chart {
        let lines = series.sorted { $0.key < $1.key }.map { JSONValue.object(["name": .string($0.key), "values": .array($0.value.map(JSONValue.number))]) }
        let props: JSONValue = ["kind": .string(kind), "title": "Deploys", "categories": .array(categories.map(JSONValue.string)), "series": .array(lines)]
        return try props.decoded(as: GeneratedUI.Chart.self)
    }

    private func drawing(_ chart: GeneratedUI.Chart, width: CGFloat = 600) -> ChartDrawing { ChartDrawing(chart, theme: .dark, size: CGSize(width: width, height: 240)) }

    /// The web UI's tests read the same file.
    @Test func theAxisHasTheStepsOfTheWebUI() throws {
        struct Cases: Decodable {
            struct Scale: Decodable { let values: [Double], min: Double, max: Double, ticks: [Double] }
            let chartScale: [Scale]
        }
        let file = URL(filePath: #filePath).appending(path: "../../../../web/src/lib/shared-cases.json").standardized
        for scale in try JSONDecoder().decode(Cases.self, from: Data(contentsOf: file)).chartScale {
            let made = ChartScale(scale.values)
            #expect(abs(made.min - scale.min) < 1e-9 && abs(made.max - scale.max) < 1e-9 && made.ticks == scale.ticks, "\(scale.values)")
        }
    }

    @Test func aValueNearTheLargestNumberStillDraws() throws {
        for values in [[1.7e308], [-1.7e308, 1.7e308], [5e-324]] {
            let scale = ChartScale(values)
            #expect(scale.min.isFinite && scale.max.isFinite && scale.max > scale.min && scale.ticks.count < 12)
        }
        #expect(ChartScale([]).ticks == [1, 0.5, 0])
        for kind in ["bar", "line"] { #expect(drawing(try chart(kind, ["Production": [1.7e308, 1, 0]])).plot.width > 0) }
    }

    @Test func thePointerReadsTheCategoryUnderIt() throws {
        let bars = drawing(try chart("bar"))
        let tuesday = bars.region(of: 1)
        #expect(bars.category(at: CGPoint(x: tuesday.midX, y: tuesday.midY)) == 1)
        #expect(bars.reading(1) == "Tue: Production 0, Staging 12")
        #expect(bars.category(at: CGPoint(x: tuesday.midX, y: 4)) == nil)
    }

    @Test func thePointerReadsTheSliceUnderIt() throws {
        let pie = drawing(try chart("pie", ["Requests": [50, 25, 25]]))
        let ring = pie.plot.width * 0.4
        // The first slice is the right half, and the others are the quarters on the left.
        #expect(pie.category(at: CGPoint(x: pie.plot.midX + ring, y: pie.plot.midY)) == 0)
        #expect(pie.category(at: CGPoint(x: pie.plot.midX - ring * 0.7, y: pie.plot.midY + ring * 0.7)) == 1)
        #expect(pie.category(at: CGPoint(x: pie.plot.midX - ring * 0.7, y: pie.plot.midY - ring * 0.7)) == 2)
        #expect(pie.category(at: CGPoint(x: pie.plot.midX, y: pie.plot.midY)) == nil)
        #expect(pie.values(0).hasPrefix("50 · 50"))
    }

    @Test func aLineStaysBetweenItsPoints() {
        let points = [CGPoint(x: 0, y: 100), CGPoint(x: 10, y: 10), CGPoint(x: 20, y: 10), CGPoint(x: 30, y: 80)]
        let box = ChartDrawing.smooth(points).boundingBoxOfPath
        #expect(box.minY >= 10 && box.maxY <= 100)
    }

    @Test(arguments: ["bar", "line", "area", "pie"]) func drawsUnusualValues(_ kind: String) throws {
        for (categories, series) in [
            (["a"], ["one": [5.0]]), (["a", "b"], ["none": [0.0, 0.0]]), (["a", "b"], ["below": [-3.0, -1.0]]),
            ((0..<3000).map { "Day \($0)" }, ["many": (0..<3000).map { Double($0 % 17) }]), (["A very long name of a category that never fits"], ["A long name of a series": [1e9]]),
        ] {
            #expect(ChartPicture.png(try chart(kind, categories: categories, series), theme: .light) != nil)
        }
    }

    @Test func voiceOverReadsEachCategory() throws {
        let view = ChartView(try chart("bar")) { .dark }
        view.frame = CGRect(x: 0, y: 0, width: 600, height: 240)
        let parts = try #require(view.accessibilityChildren() as? [NSAccessibilityElement])
        #expect(parts.map { $0.accessibilityLabel() } == ["Mon", "Tue", "Wed"])
        #expect(parts[2].accessibilityValue() as? String == "Production -2, Staging 8")
        #expect(view.accessibilityChartDescriptor?.series.count == 2)
    }

    /// Writes a sheet of charts to the folder in `CHART_PICTURES`, for a person to see.
    @Test(.enabled(if: ProcessInfo.processInfo.environment["CHART_PICTURES"] != nil)) func pictures() throws {
        let folder = URL(filePath: ProcessInfo.processInfo.environment["CHART_PICTURES"]!)
        for (name, theme) in [("dark", Theme.dark), ("light", Theme.light)] {
            for kind in ["bar", "line", "area"] { try ChartPicture.png(chart(kind), theme: theme)?.write(to: folder.appending(path: "chart-\(name)-\(kind).png")) }
            try ChartPicture.png(chart("pie", ["Requests": [50, 30, 20]]), theme: theme)?.write(to: folder.appending(path: "chart-\(name)-pie.png"))
        }
    }
}
