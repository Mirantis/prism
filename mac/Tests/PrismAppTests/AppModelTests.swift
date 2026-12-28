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

    @Test func anAddressNeedsNoSchemeButNamesAComputer() throws {
        #expect(AppModel.url(of: "myserver:3003")?.absoluteString == "http://myserver:3003")
        #expect(AppModel.url(of: " https://prism.example.com/ ")?.absoluteString == "https://prism.example.com")
        for text in ["", "http://", "file:///etc", "my server", "ftp://a"] { #expect(AppModel.url(of: text) == nil, "\(text)") }
        #expect(try testApp(["PRISM_HTTP_URL": "myserver:3003"]).address.absoluteString == "http://myserver:3003")
        let wrong = try testApp(["PRISM_HTTP_URL": "http://"])
        #expect(!wrong.isRuntimeLocal && wrong.addressProblem != nil)
        #expect(try testApp(["PRISM_HTTP_URL": ""]).address.absoluteString == LaunchOptions.standardAddress)
    }

    @Test func eachRuntimeKeepsItsOwnDrafts() async throws {
        let app = try testApp(["PRISM_HTTP_URL": ""])
        app.settings[Settings.httpURL] = "http://127.0.0.1:1"
        app.followAddress()
        let first = app.store
        let window = WindowModel(app: app, thread: nil)
        window.composer.text = "For the first"
        app.settings[Settings.httpURL] = "http://127.0.0.1:2"
        app.followAddress()
        window.runtimeChanged()
        #expect(app.store !== first && window.composer.text.isEmpty && window.thread == nil && window.isFresh)
        for _ in 0..<500 where await first.get(ComposerModel.Draft.self, "new", in: .draft) == nil { try await Task.sleep(for: .milliseconds(2)) }
        #expect(await first.get(ComposerModel.Draft.self, "new", in: .draft)?.text == "For the first")
        #expect(await app.store.get(ComposerModel.Draft.self, "new", in: .draft) == nil)
    }

    @Test func wordsForADraftThatIsNotOnTheScreenGoToItsConversation() async throws {
        let app = try testApp()
        let composer = ComposerModel(app: app)
        composer.load("a")
        composer.text = "Buy"
        let place = composer.place
        composer.load("b")
        composer.text = "Other"
        for _ in 0..<500 where await app.store.get(ComposerModel.Draft.self, "a", in: .draft) == nil { try await Task.sleep(for: .milliseconds(2)) }
        composer.add("milk", to: place)
        for _ in 0..<500 where await app.store.get(ComposerModel.Draft.self, "a", in: .draft)?.text != "Buy milk" { try await Task.sleep(for: .milliseconds(2)) }
        #expect(composer.text == "Other")
        composer.load("a")
        for _ in 0..<500 where composer.text.isEmpty { try await Task.sleep(for: .milliseconds(2)) }
        #expect(composer.text == "Buy milk")
    }

    @Test func aFileThatCouldNotUploadComesBackWithItsDraft() async throws {
        let composer = ComposerModel(app: try testApp())
        composer.load("a")
        composer.text = "See this"
        composer.add(Data("x".utf8), name: "notes.txt", type: .plainText)
        composer.load("b")
        #expect(composer.files.isEmpty)
        composer.load("a")
        #expect(composer.files.map(\.name) == ["notes.txt"])
        // Nothing answers at the address of the test, so the upload fails.
        composer.load("b")
        try await Task.sleep(for: .milliseconds(300))
        composer.load("a")
        for _ in 0..<500 where composer.files.first?.error == nil { try await Task.sleep(for: .milliseconds(2)) }
        #expect(composer.files.first?.error != nil)
    }

    @Test func aCallThatWaitsForItsConversationEndsWithTheWindow() async throws {
        let app = try testApp()
        let window = WindowModel(app: app, thread: nil)
        window.startCall()
        #expect(window.isStartingCall && app.voice.isUsed(by: window))
        window.leaveVoice()
        #expect(!window.isStartingCall)
        try await Task.sleep(for: .milliseconds(200))
        #expect(app.voice.call.status == .idle)
    }

    @Test func anOlderAnswerDoesNotReplaceANewerOne() async {
        var waiting: [CheckedContinuation<Int, Never>] = []
        let remote = Remote { await withCheckedContinuation { waiting.append($0) } }
        let first = Task { await remote.load() }
        while waiting.count < 1 { await Task.yield() }
        let second = Task { await remote.load() }
        while waiting.count < 2 { await Task.yield() }
        waiting[1].resume(returning: 2)
        await second.value
        waiting[0].resume(returning: 1)
        await first.value
        #expect(remote.value == 2)
    }

    @Test func aCommandOfAMenuKeepsTheDraft() throws {
        let window = WindowModel(app: try testApp(), thread: "t")
        window.composer.text = "Half a thought"
        window.runCommand("/context")
        #expect(window.composer.text == "Half a thought")
    }

    @Test func aFileThatIsTooLargeIsNotRead() throws {
        let file = FileManager.default.temporaryDirectory.appending(path: "prism-tests-\(UUID().uuidString).bin")
        #expect(FileManager.default.createFile(atPath: file.path(), contents: nil))
        let handle = try FileHandle(forWritingTo: file)
        try handle.truncate(atOffset: UInt64(ComposerModel.largestFile + 1))
        let composer = ComposerModel(app: try testApp())
        composer.add([file])
        #expect(composer.files.count == 1 && composer.files[0].error?.contains("10 MB") == true)
    }

    @Test func aFileFromTheAgentIsMarkedForMacOS() throws {
        let folder = FileManager.default.temporaryDirectory.appending(path: "prism-tests-" + UUID().uuidString)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let (file, copy) = (folder.appending(path: "run.command"), folder.appending(path: "copy.command"))
        try "echo hi".write(to: file, atomically: true, encoding: .utf8)
        try FileCache.quarantine(file)
        // A drag to Finder copies the file from the cache.
        try FileManager.default.copyItem(at: file, to: copy)
        for item in [file, copy] {
            let properties = try URL(filePath: item.path()).resourceValues(forKeys: [.quarantinePropertiesKey]).quarantineProperties
            #expect(properties?["LSQuarantineAgentName"] as? String == "Prism", "\(item.lastPathComponent)")
        }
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
