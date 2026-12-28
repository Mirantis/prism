import PrismUI
import SwiftUI

/// A page beside the sidebar: a column of cards under a title.
struct PageLayout<Accessory: View, Content: View>: View {
    let title: String
    let note: String
    @ViewBuilder let accessory: Accessory
    @ViewBuilder let content: Content
    @Environment(\.theme) private var theme

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 22) {
                HStack(alignment: .firstTextBaseline) {
                    VStack(alignment: .leading, spacing: 4) {
                        Text(title).font(.system(size: 24, weight: .bold)).foregroundStyle(theme.strong.color)
                        Text(note).foregroundStyle(theme.secondary.color)
                    }
                    Spacer()
                    accessory
                }
                content
            }
            .padding(28)
            .frame(maxWidth: 920)
            .frame(maxWidth: .infinity)
        }
    }
}

/// A card with a title, for lists and charts on a page.
struct PageCard<Content: View>: View {
    var title: String?
    @ViewBuilder let content: Content
    @Environment(\.theme) private var theme

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            if let title { Text(title).font(.headline).foregroundStyle(theme.strong.color) }
            VStack(alignment: .leading, spacing: 0) { content }
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(theme.card.color, in: .rect(cornerRadius: 14))
                .overlay { RoundedRectangle(cornerRadius: 14).stroke(theme.border.color) }
        }
    }
}

/// One line of a card. A thin line keeps it from the next.
struct PageRow<Content: View>: View {
    @ViewBuilder let content: Content
    @Environment(\.theme) private var theme

    var body: some View {
        HStack(spacing: 12) { content }
            .padding(.horizontal, 16)
            .padding(.vertical, 11)
            .frame(maxWidth: .infinity, alignment: .leading)
            .overlay(alignment: .bottom) { Rectangle().fill(theme.border.color.opacity(0.6)).frame(height: 1).padding(.leading, 16) }
    }
}

/// What a card says when it has nothing.
struct EmptyRow: View {
    let text: String
    @Environment(\.theme) private var theme

    var body: some View { Text(text).foregroundStyle(theme.secondary.color).padding(20).frame(maxWidth: .infinity) }
}

/// Numbers beside each other, all as tall as the tallest.
struct StatTiles<Content: View>: View {
    @ViewBuilder let content: Content
    var body: some View { HStack(spacing: 12) { content }.fixedSize(horizontal: false, vertical: true) }
}

/// One number with its name.
struct StatTile: View {
    let title: String
    let value: String
    var note = ""
    @Environment(\.theme) private var theme

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(title).font(.callout).foregroundStyle(theme.secondary.color)
            Text(value).font(.system(size: 22, weight: .semibold)).monospacedDigit().foregroundStyle(theme.strong.color)
            if !note.isEmpty { Text(note).font(.caption).foregroundStyle(theme.secondary.color) }
        }
        .padding(16)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .background(theme.card.color, in: .rect(cornerRadius: 14))
        .overlay { RoundedRectangle(cornerRadius: 14).stroke(theme.border.color) }
        .control("stat:" + title, title, value: value)
    }
}
