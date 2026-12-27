import Observation
import PrismRuntime
import PrismUI
import SwiftUI

/// Rows that load a page at a time.
struct PagedList<Item: Codable & Sendable & Hashable & Identifiable, Row: View>: View {
    let empty: String
    /// True for an item that still changes. The first page is read again while it shows one.
    var isGoing: (Item) -> Bool = { _ in false }
    let load: (String?) async throws -> PrismRuntime.Page<Item>
    @ViewBuilder let row: (Item) -> Row
    @State private var items: [Item] = []
    @State private var next: String?
    @State private var isLoaded = false
    @State private var error: String?
    @Environment(\.theme) private var theme

    var body: some View {
        PageCard {
            LazyVStack(spacing: 0) { ForEach(items) { row($0) } }
            if let error { Text(error).foregroundStyle(theme.err.color).padding(16).control("list-error", error) }
            if !isLoaded, error == nil { ProgressView().controlSize(.small).frame(maxWidth: .infinity).padding(16) }
            if isLoaded, items.isEmpty { EmptyRow(text: empty) }
            if next != nil { PressButton("load-more", "Show More") { Task { await loadNext() } }.buttonStyle(.borderless).padding(14).frame(maxWidth: .infinity) }
        }
        .task { if !isLoaded { await loadNext() } }
        .task(id: items.contains(where: isGoing)) {
            while items.contains(where: isGoing), (try? await Task.sleep(for: .seconds(5))) != nil { await refresh() }
        }
    }

    private func loadNext() async {
        do {
            let page = try await load(next)
            items += page.items.filter { item in !items.contains { $0.id == item.id } }
            (next, isLoaded, error) = (page.nextCursor, true, nil)
        } catch { self.error = error.localizedDescription }
    }

    private func refresh() async {
        guard let page = try? await load(nil) else { return }
        let fresh = Dictionary(page.items.map { ($0.id, $0) }) { a, _ in a }
        items = page.items.filter { item in !items.contains { $0.id == item.id } } + items.map { fresh[$0.id] ?? $0 }
    }
}
