import Foundation
import Observation

/// Installs Prism's runtime on this Mac with the installer that the app holds.
@MainActor
@Observable
final class RuntimeInstaller {
    enum State: Equatable { case idle, running(String), failed(String), done }

    private(set) var state = State.idle
    private(set) var output = ""
    @ObservationIgnored private let options: LaunchOptions
    @ObservationIgnored private var process: Process?

    init(options: LaunchOptions) { self.options = options }

    /// Whether the installer put a runtime here before.
    var isInstalled: Bool { FileManager.default.isExecutableFile(atPath: options.runtimeFolder.appending(path: "prism-server").path(percentEncoded: false)) }

    func install() async {
        guard let script = options.installer else { return state = .failed("This build of the app has no installer. Install Prism with the command in the documentation.") }
        if case .running = state { return }
        output = ""
        state = .running("Starting…")
        let process = Process()
        let pipe = Pipe()
        process.executableURL = URL(filePath: "/bin/bash")
        process.arguments = [script.path(percentEncoded: false)]
        process.standardOutput = pipe
        process.standardError = pipe
        process.standardInput = FileHandle.nullDevice
        self.process = process
        let code: Int32
        do {
            async let ended = Self.run(process)
            for try await line in pipe.fileHandleForReading.bytes.lines {
                output += line + "\n"
                state = .running(line)
            }
            code = try await ended
        } catch { return state = .failed(error.localizedDescription) }
        state = code == 0 ? .done : .failed(output.split(separator: "\n").last.map(String.init) ?? "The installer stopped with code \(code).")
    }

    /// The runtime is installed, and nothing answers at its address.
    func didNotStart() { state = .failed("Prism is installed, but it does not answer at \(options.installedAddress). Another program can be using that port.") }

    private static func run(_ process: Process) async throws -> Int32 {
        try await withCheckedThrowingContinuation { next in
            process.terminationHandler = { next.resume(returning: $0.terminationStatus) }
            do { try process.run() } catch { next.resume(throwing: error) }
        }
    }
}
