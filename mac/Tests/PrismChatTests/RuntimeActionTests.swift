import Foundation
import PrismRuntime
import Synchronization
import Testing

@testable import PrismChat

@Suite struct RuntimeActionTests {
    private func file(_ text: String?) throws -> URL {
        let folder = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let file = folder.appending(path: "agent.prism")
        try text.map { try Data($0.utf8).write(to: file) }
        return file
    }

    @Test(arguments: ["an earlier backup", nil]) func aBackupReplacesTheFile(before: String?) async throws {
        let target = try file(before)
        try await StubRuntime.client { _, _, _, _ in (200, "backup") }.saveBackup(to: target)
        #expect(try String(contentsOf: target, encoding: .utf8) == #""backup""#)
        #expect(try FileManager.default.contentsOfDirectory(atPath: target.deletingLastPathComponent().path) == ["agent.prism"])
    }

    @Test func aFailedBackupKeepsTheFileThatWasThere() async throws {
        let target = try file("an earlier backup")
        await #expect(throws: RuntimeError.self) { try await StubRuntime.client { _, _, _, _ in (500, ["error": "The disk is full."]) }.saveBackup(to: target) }
        #expect(try String(contentsOf: target, encoding: .utf8) == "an earlier backup")
    }

    @Test func aLinkCodeAsksForTheKindThatTheRuntimeKnows() async throws {
        let kinds = Mutex<[String?]>([])
        let client = StubRuntime.client { _, _, _, body in
            kinds.withLock { $0.append(body?["type"]?.string) }
            return (200, ["code": "ABC123"])
        }
        let agent = try JSONValue.object(["agentId": "a", "userId": "u", "name": "Ada", "threadMode": "multi"]).decoded(as: AgentSummary.self)
        for kind in [RuntimeClient.LinkKind.directMessage, .channel] { #expect(try await client.verificationCode("slack", kind, connection: "T1", agent: agent) == "ABC123") }
        #expect(kinds.withLock { $0 } == ["DM", "CHANNEL"])
    }

    @Test func anUpdateLooksForAReleaseFirst() async throws {
        #expect(try await StubRuntime.client { _, _, _, _ in (202, ["ok": true, "version": "2026.12.24"]) }.applyUpdate() == "2026.12.24")
        await #expect { _ = try await StubRuntime.client { _, _, _, _ in (409, ["error": "Already up to date (2026.12.23)."]) }.applyUpdate() } throws: {
            ($0 as? RuntimeError)?.isConflict == true && $0.localizedDescription == "Already up to date (2026.12.23)."
        }
    }
}
