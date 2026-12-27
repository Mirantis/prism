import Foundation
import Observation

/// Runs a closure now, and again after each change of an observable value that it read.
@MainActor
final class Tracker {
    private let body: @MainActor () -> Void
    private var isPending = false

    init(_ body: @escaping @MainActor () -> Void) {
        self.body = body
        run()
    }

    private func run() {
        isPending = false
        withObservationTracking(body) { [weak self] in
            Task { @MainActor in self?.schedule() }
        }
    }

    private func schedule() {
        guard !isPending else { return }
        isPending = true
        run()
    }
}
