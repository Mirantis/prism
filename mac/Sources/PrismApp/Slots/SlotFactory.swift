import AppKit
import PrismGeneratedUI
import PrismRuntime
import PrismText
import PrismTranscript
import PrismUI
import SwiftUI

/// Makes the views that messages hold: images, charts, buttons and cards.
@MainActor
final class SlotFactory {
    private let app: AppModel
    private let window: WindowModel
    private weak var transcript: TranscriptView?
    /// Presses a button of an extension's page. A conversation has none.
    private let pressPage: ((String) async throws -> Void)?

    init(app: AppModel, window: WindowModel, transcript: TranscriptView, pressPage: ((String) async throws -> Void)? = nil) {
        self.app = app
        self.window = window
        self.transcript = transcript
        self.pressPage = pressPage
    }

    func view(for slot: Slot) -> (any SlotView)? {
        switch slot.content {
        case .image, .dataImage: ImageSlot(app: app) { [weak transcript] in transcript?.imageSized($0) }
        case .working: hosted(slot, resizes: false)
        case .chart(let chart): ChartSlot(app: app, chart: chart)
        case .buttons, .question, .signIn, .help: hosted(slot, resizes: true)
        }
    }

    private func hosted(_ slot: Slot, resizes: Bool) -> HostedSlot {
        HostedSlot(content: slot.content, body: { [app, window, pressPage, weak self] content, height in
            AnyView(Themed(app: app) { SlotBody(app: app, window: window, content: content, message: self?.message(slot.id), pressPage: pressPage) }
                .frame(maxHeight: resizes ? nil : .infinity, alignment: .topLeading)
                .fixedSize(horizontal: false, vertical: resizes)
                .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { if resizes { height($0) } }
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading))
        }, resized: { [weak transcript] in transcript?.measured(slot.id, height: $0) })
    }

    /// The message that holds a slot.
    private func message(_ slot: String) -> String? {
        transcript?.rows.last { row in
            guard let message = row.message, message.blocks?.isEmpty == false else { return false }
            let ids = message.blocks?.compactMap { $0["id"]?.string } ?? []
            return ids.contains { slot.contains($0) }
        }?.id
    }
}
