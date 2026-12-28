import Foundation
import PrismRuntime
import Testing

@testable import PrismApp

@MainActor
@Suite struct SettingsTests {
    private func file(_ text: String?) throws -> URL {
        let folder = FileManager.default.temporaryDirectory.appending(path: "prism-tests-" + UUID().uuidString)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let url = folder.appending(path: "settings.json")
        if let text { try text.write(to: url, atomically: true, encoding: .utf8) }
        return url
    }

    @Test func aChangeKeepsEverythingElseInTheFile() throws {
        let url = try file("{\n  \"zebra\": [1,2],\n  \"httpUrl\": \"http://a\",\n  \"note\": \"mac, \\\"x\\\"\"\n}\n")
        let store = SettingsStore(file: url)
        #expect(store[Settings.httpURL] == "http://a")
        store[Settings.density] = .compact
        store[Settings.httpURL] = "http://b"
        #expect(try String(contentsOf: url, encoding: .utf8)
            == "{\n  \"zebra\": [1,2],\n  \"httpUrl\": \"http://b\",\n  \"note\": \"mac, \\\"x\\\"\",\n  \"mac\": {\n    \"density\": \"compact\"\n  }\n}\n")
        store[Settings.density] = .comfortable
        #expect(try String(contentsOf: url, encoding: .utf8) == "{\n  \"zebra\": [1,2],\n  \"httpUrl\": \"http://b\",\n  \"note\": \"mac, \\\"x\\\"\"\n}\n")
    }

    @Test func aNewFileIsMade() throws {
        let url = try file(nil)
        let store = SettingsStore(file: url)
        store[Settings.appearance] = .light
        #expect(SettingsStore(file: url)[Settings.appearance] == .light)
        store[Settings.appearance] = .auto
        #expect(try JSONDecoder().decode(JSONValue.self, from: Data(contentsOf: url)) == .object([:]))
    }

    @Test func aFileThatIsNotAnObjectIsLeftAlone() throws {
        for text in ["[1]", "{ broken"] {
            let url = try file(text)
            let store = SettingsStore(file: url)
            #expect(store.problem != nil)
            store[Settings.density] = .compact
            #expect(try String(contentsOf: url, encoding: .utf8) == text)
        }
    }

    @Test func aFileThatCannotBeReadIsLeftAlone() throws {
        let url = try file(nil)
        let data = try #require("{\"theme\": \"nord\"}".data(using: .utf16))
        try data.write(to: url)
        let store = SettingsStore(file: url)
        store[Settings.density] = .compact
        #expect(try Data(contentsOf: url) == data)
        #expect(store.problem != nil)
    }

    @Test func onlyTheWatchedFileCounts() async throws {
        let url = try file("{}")
        try await Task.sleep(for: .milliseconds(200))
        var changes = 0
        let watcher = FileWatcher(file: url) { changes += 1 }
        try await Task.sleep(for: .milliseconds(200))
        for index in 0..<5 { try "x".write(to: url.deletingLastPathComponent().appending(path: "agent-\(index).db"), atomically: false, encoding: .utf8) }
        try await Task.sleep(for: .milliseconds(500))
        #expect(changes == 0)
        try "{ }".write(to: url, atomically: true, encoding: .utf8)
        for _ in 0..<100 where changes == 0 { try await Task.sleep(for: .milliseconds(20)) }
        #expect(changes > 0)
        withExtendedLifetime(watcher) {}
    }

    @Test func unknownValuesCountAsNotSet() throws {
        let store = SettingsStore(file: try file(#"{"mac":{"density":"huge","messageSize":"big","ligatures":false}}"#))
        #expect(store[Settings.density] == .comfortable)
        #expect(store[Settings.messageSize] == 14)
        #expect(store[Settings.ligatures] == false)
    }

    @Test func anEditByHandShowsAtOnce() async throws {
        let url = try file("{}")
        let store = SettingsStore(file: url)
        try await Task.sleep(for: .milliseconds(200))
        try #"{"mac":{"density":"compact"}}"#.write(to: url, atomically: true, encoding: .utf8)
        for _ in 0..<100 where store[Settings.density] != .compact { try await Task.sleep(for: .milliseconds(20)) }
        #expect(store[Settings.density] == .compact)
    }

    @Test func aBackgroundRunNeverWrites() throws {
        let url = try file("{}")
        let store = SettingsStore(file: url, canWrite: false)
        store[Settings.density] = .compact
        #expect(store[Settings.density] == .compact)
        #expect(try String(contentsOf: url, encoding: .utf8) == "{}")
    }
}
