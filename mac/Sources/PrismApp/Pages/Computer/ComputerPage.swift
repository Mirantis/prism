import PrismRuntime
import PrismUI
import SwiftUI

/// The agent's computers. One shows its screen.
struct ComputerPage: View {
    let app: AppModel
    @State private var remote: Remote<[ComputerSummary]>
    @State private var chosen: String?
    @State private var name = ""
    @Environment(\.theme) private var theme

    init(app: AppModel, computer: String?) {
        self.app = app
        _chosen = State(initialValue: computer)
        _remote = State(initialValue: Remote { try await app.chat.client.computers() })
    }

    var body: some View {
        PageLayout(title: "Computer", note: "The desktops that the agent works on.") {} content: {
            RemoteView(remote: remote) { list in
                let computer = list.first { $0.id == chosen } ?? list.first
                if list.count > 1 {
                    PageCard { ForEach(list) { item in ComputerRow(app: app, computer: item, isChosen: item.id == computer?.id) { chosen = item.id } } }
                }
                if let computer {
                    ComputerView(app: app, summary: computer).id(computer.id + computer.connection)
                    if computer.kind == "remote" { manage(computer) }
                } else { EmptyRow(text: "This runtime has no computer. The container image has one.") }
            }
        }
        // A computer that connects or leaves changes the list.
        .onChange(of: app.chat.computer) { Task { await remote.load() } }
    }

    private func manage(_ computer: ComputerSummary) -> some View {
        PageCard(title: "This computer") {
            PageRow {
                NamedField(id: "computer-name", title: "Name", value: computer.name) { next in remote.change { try await app.chat.client.renameComputer(computer.id, next) } }
                ConfirmButton(id: "remove-computer", title: "Remove", question: "Remove \(computer.name)?", note: "The agent can’t use it any more.") {
                    remote.change { try await app.chat.client.removeComputer(computer.id) }
                }
            }
        }
    }
}
