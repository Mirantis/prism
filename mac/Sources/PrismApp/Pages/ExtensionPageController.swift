import AppKit
import PrismRuntime
import PrismText
import PrismTranscript
import PrismUI
import SwiftUI

/// A page of an extension. It uses the transcript's own drawing, and follows the page while it shows.
@MainActor
final class ExtensionPageController: NSViewController {
    let transcript = TranscriptView()
    private let app: AppModel
    private let id: String
    private let page: String
    private var slots: SlotFactory!
    private var trackers: [Tracker] = []
    private var loading: Task<Void, Never>?
    private var interval: Double?
    private var shown: TranscriptRow?

    init(app: AppModel, window: WindowModel, id: String, page: String) {
        (self.app, self.id, self.page) = (app, id, page)
        super.init(nibName: nil, bundle: nil)
        slots = SlotFactory(app: app, window: window, transcript: transcript) { [weak self] element in
            guard let self else { return }
            try await app.chat.client.pressExtensionPage(id, page, element: element)
            await load()
        }
    }

    required init?(coder: NSCoder) { nil }

    override func loadView() {
        view = FlippedView()
        transcript.autoresizingMask = [.width, .height]
        transcript.opensAtTop = true
        view.addSubview(transcript)
        transcript.handlers.makeSlot = { [weak self] in self?.slots.view(for: $0) }
        transcript.handlers.link = { [weak self, app] in LinkOpener.open($0, settings: app.settings, window: self?.view.window) }
        trackers = [
            Tracker { [weak self] in
                guard let self else { return }
                transcript.theme = app.theme
                transcript.style = app.textStyle
                transcript.maximumWidth = max(app.settings[Settings.conversationWidth].points, 880)
            },
            // The runtime says when the page has something new.
            Tracker { [weak self] in
                guard let self else { return }
                _ = app.chat.pageChanges.first { $0.key.extensionId == self.id && $0.key.page == self.page }?.value
                Task { await self.load() }
            },
            // A page that came back at launch shows before the app knows its extension.
            Tracker { [weak self] in self?.repeatLoading() },
        ]
        transcript.cover = (60, 24)
    }

    override func viewDidDisappear() {
        super.viewDidDisappear()
        loading?.cancel()
    }

    private var details: Extension.Page? { app.chat.extensions.first { $0.id == id }?.pages.first { $0.name == page } }

    private func repeatLoading() {
        let seconds = details?.refreshSeconds
        guard seconds != interval else { return }
        interval = seconds
        loading?.cancel()
        guard let seconds else { return }
        loading = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(max(seconds, 1)))
                if !Task.isCancelled { await self?.load() }
            }
        }
    }

    /// A page that cannot be read again keeps what it showed, under the reason.
    private func load() async {
        do {
            shown = TranscriptRow(id: "page", kind: .page(try await app.chat.client.extensionPage(id, page)))
            transcript.show([shown!], animated: false)
        } catch {
            let rules = (error as? RuntimeError)?.issues.map { "\n- " + $0 }.joined() ?? ""
            transcript.show([TranscriptRow(id: "page-error", kind: .note(error.localizedDescription + rules, isError: true)), shown].compactMap { $0 }, animated: false)
        }
    }
}
