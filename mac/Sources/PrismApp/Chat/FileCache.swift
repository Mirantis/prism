import CoreServices
import Foundation
import PrismRuntime

/// Attachments on disk. macOS removes them when it needs the space.
actor FileCache {
    static let shared = FileCache()
    private let folder = URL.cachesDirectory.appending(path: "Prism/Attachments")
    private var loading: [String: Task<URL, any Error>] = [:]

    /// Marks a file as one that came from elsewhere, so macOS checks it before it opens, as it does for a download.
    static func quarantine(_ file: URL) throws {
        var file = file
        var values = URLResourceValues()
        values.quarantineProperties = [kLSQuarantineTypeKey as String: kLSQuarantineTypeOtherDownload as String, kLSQuarantineAgentNameKey as String: "Prism"]
        try file.setResourceValues(values)
    }

    /// The file under its own name, so Quick Look and a drag to Finder show that name.
    func file(_ file: Attachment, from client: RuntimeClient) async throws -> URL {
        let name = file.filename.replacing("/", with: ":")
        let url = folder.appending(path: file.id.replacing("/", with: "_")).appending(path: name.isEmpty || name.hasPrefix(".") ? "file" + name : name)
        if FileManager.default.fileExists(atPath: url.path) { return url }
        if let task = loading[file.id] { return try await task.value }
        let task = Task {
            let data = try await client.attachment(file.id)
            try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
            // The file gets its name only once it has the mark.
            let part = url.deletingLastPathComponent().appending(path: "." + UUID().uuidString)
            try data.write(to: part)
            try Self.quarantine(part)
            try FileManager.default.moveItem(at: part, to: url)
            return url
        }
        loading[file.id] = task
        defer { loading[file.id] = nil }
        return try await task.value
    }
}
