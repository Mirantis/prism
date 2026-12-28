import Foundation
import Observation

/// Runs a closure now, and again after each change of an observable value that it read.
@MainActor
final class Tracker {
    private let body: @MainActor () -> Void

    init(_ body: @escaping @MainActor () -> Void) {
        self.body = body
        run()
    }

    private func run() {
        withObservationTracking(body) { [weak self] in
            Task { @MainActor in self?.run() }
        }
    }
}
