import PrismUI
import SwiftUI

/// The files of the message being written.
struct FileChips: View {
    let model: ComposerModel
    @Environment(\.theme) private var theme

    var body: some View {
        ScrollView(.horizontal) {
            HStack(spacing: 6) {
                ForEach(model.files) { file in
                    HStack(spacing: 6) {
                        if file.isUploading {
                            ProgressView().controlSize(.mini)
                        } else {
                            Image(systemName: file.error == nil ? symbol(file) : "exclamationmark.triangle.fill").foregroundStyle(file.error == nil ? theme.accent.color : theme.err.color)
                        }
                        Text(file.name).lineLimit(1).truncationMode(.middle).frame(maxWidth: 180)
                        PressButton("remove-file:" + file.name, "Remove \(file.name)", symbol: "xmark") { model.remove(file.id) }
                            .buttonStyle(.plain).font(.system(size: 10, weight: .bold)).foregroundStyle(theme.secondary.color)
                    }
                    .font(.callout)
                    .padding(.horizontal, 10)
                    .frame(height: 28)
                    .background(theme.selected.color, in: .capsule)
                    .help(file.error ?? file.name)
                    .control("file:" + file.name, file.name, value: file.error ?? (file.isUploading ? "uploading" : "ready"))
                }
            }
        }
        .scrollIndicators(.never)
    }

    private func symbol(_ file: ComposerModel.File) -> String {
        switch file.attachment?.category {
        case .image: "photo"
        case .pdf: "doc.richtext"
        default: "doc.text"
        }
    }
}
