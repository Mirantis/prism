import PrismRuntime
import SwiftUI

/// Which computer the person takes control of, and the agent's request that they do it for.
struct ComputerTakeover: Hashable {
    let computer: ComputerSummary
    let help: String?
}

/// A computer in the whole window, as large as fits, while the person has control of it.
struct ComputerTakeoverView: View {
    let app: AppModel
    let takeover: ComputerTakeover
    let returned: () -> Void

    var body: some View {
        ComputerView(app: app, takeover: takeover, returned: returned)
            .padding(20)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}
