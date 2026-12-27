import AppKit
import PrismGeneratedUI
import PrismRuntime
import PrismText
import PrismTranscript
import PrismUI

/// A chart in a message, with a menu that copies it or saves it as a picture.
final class ChartSlot: ChartView, SlotView {
    private let app: AppModel
    private let save = NSView()
    let isReusable = true

    init(app: AppModel, chart: GeneratedUI.Chart) {
        self.app = app
        super.init(chart) { app.theme }
        let menu = NSMenu()
        menu.addItem(withTitle: "Copy Picture", action: #selector(copyPicture), keyEquivalent: "").target = self
        menu.addItem(withTitle: "Save Picture…", action: #selector(choose), keyEquivalent: "").target = self
        self.menu = menu
        setAccessibilityCustomActions([NSAccessibilityCustomAction(name: "Copy Picture", target: self, selector: #selector(copyPicture))])
        save.setAccessibilityElement(false)
        addSubview(save)
        name()
    }

    required init?(coder: NSCoder) { nil }

    func show(_ content: SlotContent) -> Bool {
        guard case .chart(let next) = content else { return false }
        chart = next
        name()
        return true
    }

    /// Names the chart for the automation socket.
    private func name() {
        guard ControlRegistry.shared.isOn else { return }
        ControlRegistry.shared.set(.init(id: "chart:" + chart.title, label: chart.title, value: chart.kind.rawValue), for: self)
        ControlRegistry.shared.set(.init(id: "save-chart:" + chart.title, label: "Save Picture", fill: { [weak self] in try? self?.picture?.write(to: URL(filePath: $0)) }), for: save)
    }

    private var picture: Data? { ChartPicture.png(chart, theme: app.theme) }

    @objc private func copyPicture() -> Bool {
        guard let picture else { return false }
        Clipboard.copy(png: picture)
        return true
    }

    @objc private func choose() {
        guard !app.options.isBackground else { return }
        let panel = NSSavePanel()
        panel.allowedContentTypes = [.png]
        panel.nameFieldStringValue = ChartPicture.fileName(chart)
        guard panel.runModal() == .OK, let url = panel.url else { return }
        do { try picture?.write(to: url) } catch { NSAlert(error: error).runModal() }
    }
}
