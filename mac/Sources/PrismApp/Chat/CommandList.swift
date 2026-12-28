import PrismChat
import PrismUI
import SwiftUI

/// The commands that match what the person typed after `/`.
struct CommandList: View {
    let model: ComposerModel
    @Environment(\.theme) private var theme

    var body: some View {
        let commands = model.commands
        ScrollViewReader { proxy in
            ScrollView {
                VStack(spacing: 1) {
                    ForEach(Array(commands.enumerated()), id: \.element.id) { index, command in
                        PressButton("command:" + command.name, command.name) {
                            model.select(index)
                            model.complete()
                        } content: {
                            HStack(alignment: .firstTextBaseline, spacing: 10) {
                                Text(command.name).fontWeight(.semibold).foregroundStyle(theme.strong.color)
                                Text(command.detail).lineLimit(1).foregroundStyle(theme.secondary.color)
                                Spacer(minLength: 0)
                            }
                            .padding(.horizontal, 10)
                            .frame(height: 30)
                            .background(index == model.selected ? theme.selected.color : .clear, in: .rect(cornerRadius: 7))
                            .contentShape(.rect)
                        }
                        .buttonStyle(.plain)
                        .id(index)
                    }
                }
                .padding(6)
            }
            .onChange(of: model.selected) { proxy.scrollTo(model.selected) }
        }
        .frame(height: min(CGFloat(commands.count) * 31 + 11, 230))
        .background(theme.card.color, in: .rect(cornerRadius: 12))
        .overlay { RoundedRectangle(cornerRadius: 12).stroke(theme.border.color) }
        .shadow(color: .black.opacity(0.15), radius: 12, y: 4)
    }
}
