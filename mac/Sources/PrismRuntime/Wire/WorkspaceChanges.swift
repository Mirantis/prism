import Foundation

/// The uncommitted changes in a conversation's folder.
public struct WorkspaceChanges: Codable, Sendable, Hashable {
    public struct File: Codable, Sendable, Hashable, Identifiable {
        public let path: String
        public let additions: Int
        public let deletions: Int
        public let untracked: Bool
        public var id: String { path }
    }
    public struct Line: Sendable, Hashable, Identifiable {
        public enum Kind: Sendable { case same, added, removed, place }
        public let id: Int
        public let kind: Kind
        public let text: String
    }

    public let workspaceRoot: String
    public let files: [File]
    public let patch: String
    /// A file or a part of the patch is not in the answer.
    public let truncated: Bool

    /// The lines of each file. The patch has the files in the order of `files`.
    public func lines() -> [[Line]] {
        var result: [[Line]] = []
        var isInHeader = false
        // Swift reads the two characters of a Windows line end as one, which is not a newline.
        let patch = patch.replacing("\r\n", with: "\n")
        for (id, text) in patch.split(separator: "\n", omittingEmptySubsequences: false).enumerated() {
            if text.hasPrefix("diff --git ") {
                result.append([])
                isInHeader = true
                continue
            }
            guard !result.isEmpty else { continue }
            if text.hasPrefix("@@") {
                isInHeader = false
                result[result.count - 1].append(Line(id: id, kind: .place, text: String(text)))
            } else if isInHeader {
                if text.hasPrefix("Binary files") { result[result.count - 1].append(Line(id: id, kind: .place, text: "Not a text file")) }
            } else if let mark = text.first {
                let kind: Line.Kind = mark == "+" ? .added : mark == "-" ? .removed : mark == "\\" ? .place : .same
                result[result.count - 1].append(Line(id: id, kind: kind, text: String(text.dropFirst())))
            }
        }
        return result
    }
}
