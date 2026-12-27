import Observation

/// Something that the runtime holds: the value that was read last, and why the last read or change failed.
@MainActor
@Observable
final class Remote<Value: Sendable> {
    private(set) var value: Value?
    private(set) var error: String?
    private(set) var isBusy = false
    @ObservationIgnored private let read: () async throws -> Value

    init(_ read: @escaping () async throws -> Value) { self.read = read }

    func load() async {
        do {
            value = try await read()
            error = nil
        } catch is CancellationError {
        } catch { self.error = error.localizedDescription }
    }

    /// Reads a value that changes by itself again. The last value and the reason of a failed change stay on the screen.
    func refresh() async {
        guard value != nil, !isBusy, let next = try? await read(), !isBusy else { return }
        value = next
    }

    /// Waits for work that takes long, with the value still in use. A failure stays on the screen.
    func follow(_ work: @escaping () async throws -> Void) async {
        do { try await work() } catch { self.error = error.localizedDescription }
        await refresh()
    }

    /// Makes a change, then reads the value again. A failure of the change stays on the screen.
    func change(_ work: @escaping () async throws -> Void) {
        guard !isBusy else { return }
        isBusy = true
        Task {
            var failure: String?
            do { try await work() } catch { failure = error.localizedDescription }
            await load()
            if let failure { error = failure }
            isBusy = false
        }
    }
}
