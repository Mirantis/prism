import PrismUI
import PrismVoice
import SwiftUI

/// Takes the place of the composer's text while a person dictates.
struct DictationBar: View {
    let dictation: Dictation
    @Environment(\.theme) private var theme

    var body: some View {
        HStack(spacing: 10) {
            if dictation.status == .transcribing {
                ProgressView().controlSize(.small)
                Text("Writing it down…").foregroundStyle(theme.secondary.color)
                Spacer()
            } else {
                HStack(spacing: 2) {
                    ForEach(Array(dictation.levels.enumerated()), id: \.offset) { _, level in
                        Capsule().fill(theme.accent.color).frame(width: 3, height: 3 + CGFloat(level) * 21)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .trailing)
                .accessibilityHidden(true)
                if let start = dictation.startedAt { Text(start, style: .timer).monospacedDigit().foregroundStyle(theme.secondary.color) }
            }
            PressButton("cancel-dictation", "Cancel", symbol: "xmark") { Task { await dictation.cancel() } }
            if dictation.status == .recording {
                PressButton("finish-dictation", "Done", symbol: "checkmark") { Task { await dictation.finish() } }
            }
        }
        .buttonStyle(.borderless)
        .frame(height: 26)
        .control("dictation", "Dictation", value: dictation.status == .transcribing ? "transcribing" : "recording")
    }
}
