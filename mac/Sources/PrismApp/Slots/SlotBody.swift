import PrismGeneratedUI
import PrismRuntime
import PrismText
import SwiftUI

/// Chooses the view for what a message holds.
struct SlotBody: View {
    let app: AppModel
    let window: WindowModel
    let content: SlotContent
    let message: String?
    var pressPage: ((String) async throws -> Void)?

    var body: some View {
        switch content {
        case .image, .dataImage, .chart: EmptyView()
        case .working(let queued): WorkingView(window: window, isQueued: queued)
        case .buttons(let ui, let buttons, let pressed):
            ActionButtons(ui: ui, buttons: buttons, pressed: pressed, canRepeat: pressPage != nil) { element in
                if let pressPage { return try await pressPage(element) }
                guard let message, let thread = window.thread else { return }
                try await app.chat.press(ui: ui, element: element, message: message, thread: thread)
            } open: { LinkOpener.open($0, settings: app.settings, window: NSApp.mainWindow) }
        case .question(let card):
            QuestionCardView(card: card, viewer: app.chat.viewer) { answers in
                guard let message, let thread = window.thread else { return }
                try await app.chat.answer(card, answers, in: message, thread: thread)
            }
        case .signIn(let request): SignInCard(app: app, request: request)
        case .help(let help): HelpCard(app: app, help: help)
        }
    }
}
