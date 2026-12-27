import AppKit
import PrismRuntime
import Quartz

/// Shows an attachment in Quick Look. The file is loaded into the app's caches first.
@MainActor
final class FilePreview: NSObject, @preconcurrency QLPreviewPanelDataSource {
    private let app: AppModel
    private var url: URL?

    init(app: AppModel) { self.app = app }

    func show(_ file: Attachment, failed: @escaping (String) -> Void) {
        Task {
            do {
                url = try await FileCache.shared.file(file, from: app.chat.client)
                guard !app.options.isBackground, let panel = QLPreviewPanel.shared() else { return }
                panel.dataSource = self
                panel.reloadData()
                panel.makeKeyAndOrderFront(nil)
            } catch {
                failed(error.localizedDescription)
            }
        }
    }

    func numberOfPreviewItems(in panel: QLPreviewPanel!) -> Int { url == nil ? 0 : 1 }
    func previewPanel(_ panel: QLPreviewPanel!, previewItemAt index: Int) -> (any QLPreviewItem)! { url as NSURL? }
}
