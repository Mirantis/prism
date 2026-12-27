import AppKit
import PrismRuntime
import Testing

@testable import PrismApp

/// The app's model with a folder of its own and a runtime that never answers.
@MainActor
func testApp(_ environment: [String: String] = [:]) throws -> AppModel {
    _ = NSApplication.shared
    let folder = FileManager.default.temporaryDirectory.appending(path: "prism-tests-" + UUID().uuidString)
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    let own = ["PRISM_SETTINGS": folder.appending(path: "settings.json").path(), "PRISM_APP_DATA": folder.appending(path: "data").path(), "PRISM_HTTP_URL": "http://127.0.0.1:1"]
    return AppModel(options: LaunchOptions(environment: own.merging(environment) { $1 }, arguments: []))
}

@MainActor
@Suite struct AppModelTests {
    @Test func whatIWroteMovesIntoTheNewConversation() async throws {
        let app = try testApp()
        let composer = ComposerModel(app: app)
        composer.load(nil)
        composer.text = "Plan the week"
        composer.saveNow()
        composer.move(to: "t")
        for _ in 0..<500 where composer.isUnsaved { try await Task.sleep(for: .milliseconds(2)) }
        #expect(composer.text == "Plan the week")
        #expect(await app.store.get(ComposerModel.Draft.self, "t", in: .draft)?.text == "Plan the week")
        for _ in 0..<500 where await app.store.get(ComposerModel.Draft.self, "new", in: .draft) != nil { try await Task.sleep(for: .milliseconds(2)) }
        #expect(await app.store.get(ComposerModel.Draft.self, "new", in: .draft) == nil)
    }

    @Test func anEmptyComposerShowsTheDraftOfTheConversation() async throws {
        let app = try testApp()
        await app.store.set(ComposerModel.Draft(text: "Earlier words", files: []), "t", in: .draft)
        let composer = ComposerModel(app: app)
        composer.load(nil)
        composer.move(to: "t")
        for _ in 0..<500 where composer.text.isEmpty { try await Task.sleep(for: .milliseconds(2)) }
        #expect(composer.text == "Earlier words")
    }

    @Test func thereIsNoUpdateNoticeWithoutAnUpdate() throws {
        let app = try testApp()
        #expect(app.updates.notice == nil)
    }

    @Test func aDevelopmentBuildStaysInTheBackground() {
        let plain = LaunchOptions(environment: [:], arguments: ["Prism"])
        #expect(plain.isBackground && !plain.canWriteSettings && !plain.allowsUpdates)
        #expect(plain.dataFolder.lastPathComponent == "Development")
        #expect(!LaunchOptions(environment: [:], arguments: ["Prism", "--show"]).isBackground)
        let test = LaunchOptions(environment: ["PRISM_SETTINGS": "/tmp/s/settings.json", "PRISM_HTTP_URL": "", "PRISM_TEST_UPDATES": "1"], arguments: [])
        #expect(test.canWriteSettings && test.allowsUpdates && test.address == nil)
        #expect(test.themesFolder.path() == "/tmp/s/themes")
    }
}
