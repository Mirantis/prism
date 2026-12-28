import PrismChat
import PrismRuntime
import PrismUI
import SwiftUI

/// The conversations by day. The selection follows the window, and the arrow keys move it.
struct SidebarView: View {
    let app: AppModel
    @Bindable var window: WindowModel
    @Environment(\.theme) private var theme

    var body: some View {
        List(selection: selection) {
            Section { ForEach(places, id: \.page) { place($0) } }
            if app.chat.isThreadListStale { failure }
            ForEach(ThreadGroup.groups(of: app.chat.threads)) { group in
                Section(group.title) {
                    ForEach(group.threads) { row($0).tag(Selection.thread($0.id)) }
                }
            }
        }
        .listStyle(.sidebar)
        .scrollContentBackground(.hidden)
        .font(.system(size: textSize))
        .overlay { if app.chat.threads.isEmpty, !app.chat.isThreadListStale { empty } }
        .safeAreaInset(edge: .bottom, spacing: 0) {
            VStack(spacing: 0) {
                UpdateCard(center: app.updates)
                AgentFooter(chat: app.chat)
            }
        }
        .background { background }
        .accessibilityLabel("Conversations")
    }

    private func row(_ thread: ConversationThread) -> some View {
        let isSelected = thread.id == window.thread
        return ThreadRow(thread: thread, chat: app.chat)
            .control("thread:" + thread.id, thread.displayName, value: isSelected ? "selected" : nil, press: { window.open(thread: thread.id) })
            .contextMenu {
                Button("Open in New Window") { app.openWindow(thread: thread.id) }
                Button("Copy Link") { Clipboard.copy(AppLink.url(of: thread.id).absoluteString) }
                Button("Copy Name") { Clipboard.copy(thread.displayName) }
            }
    }

    private enum Selection: Hashable { case thread(String), page(WindowModel.Page) }

    private var selection: Binding<Selection?> {
        Binding { window.page == .chat ? window.thread.map(Selection.thread) : .page(window.page) } set: { next in
            switch next {
            case .thread(let id): window.open(thread: id)
            case .page(let page): window.page = page
            case nil: break
            }
        }
    }

    // MARK: Pages

    private struct Place { let page: WindowModel.Page, title: String, symbol: String, id: String }

    private var places: [Place] {
        var places = [Place(page: .tasks, title: "Tasks", symbol: "clock", id: "tasks"), Place(page: .activity, title: "Activity", symbol: "chart.bar", id: "activity")]
        if app.hasComputer { places.append(Place(page: .computer, title: "Computer", symbol: "display", id: "computer")) }
        for item in app.chat.extensions where item.enabled {
            places += item.pages.map { Place(page: .extensionPage(id: item.id, page: $0.name), title: $0.title, symbol: "puzzlepiece.extension", id: item.id + "/" + $0.name) }
        }
        return places
    }

    private func place(_ place: Place) -> some View {
        Label { Text(place.title).fontWeight(.regular) } icon: { Image(systemName: place.symbol).foregroundStyle(theme.secondary.color) }
            .tag(Selection.page(place.page))
            .control("page:" + place.id, place.title, value: window.page == place.page ? "selected" : nil, press: { window.page = place.page })
    }

    private var textSize: CGFloat {
        let size = app.settings[Settings.sidebarTextSize]
        return size >= Settings.smallestSidebarText ? size : NSFont.preferredFont(forTextStyle: .body).pointSize
    }

    @ViewBuilder private var background: some View {
        if app.settings[Settings.interfaceStyle] == .solid {
            theme.sidebar.color.ignoresSafeArea()
        } else if app.settings[Settings.tintInterface] {
            theme.sidebar.color.opacity(0.55).ignoresSafeArea()
        }
    }

    private var failure: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text("Conversations could not be loaded.").foregroundStyle(theme.secondary.color).lineLimit(3).fixedSize(horizontal: false, vertical: true)
            PressButton("reload-conversations", "Try Again") { Task { await app.chat.loadThreads() } }.buttonStyle(.plain).foregroundStyle(theme.accent.color)
        }
        .font(.callout)
        .selectionDisabled()
    }

    private var empty: some View {
        Text(app.chat.isAgentLoaded ? "Your conversations appear here." : app.chat.connectError == nil ? "" : "Not connected")
            .font(.callout).foregroundStyle(theme.secondary.color).multilineTextAlignment(.center).padding()
    }
}
