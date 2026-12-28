#if DEBUG || AUTOMATION
    import AppKit
    import PrismRuntime
    import PrismTranscript
    import PrismUI

    /// Lets a test read and use the app through a Unix socket, without the pointer, the keyboard or a visible
    /// window. Each line is one JSON request, and each answer is one line.
    ///
    ///     {"op":"tree"}                               what every window shows
    ///     {"op":"press","id":"send"}                  presses a control or a button of a message
    ///     {"op":"fill","id":"composer","text":"Hi"}   sets the text of a field
    ///     {"op":"key","key":"cmd+f"}                  types a key
    ///     {"op":"command","id":"new-conversation"}    runs a menu command, by its id or its title
    ///     {"op":"menus"}                              the menu bar with its shortcuts
    ///     {"op":"wait","text":"Done","seconds":5}     waits until the text shows
    ///     {"op":"snapshot","path":"/tmp/a.png"}       takes a picture of a window
    ///     {"op":"close","title":"Extensions"}        closes a window
    ///     {"op":"copy-table"}                        copies the newest table, as its menu does
    ///     {"op":"clipboard"}                         the text that the app copied; a background run has a clipboard of its own
    ///     {"op":"drop","path":"/tmp/a.txt"}          drops a file on the composer
    ///     {"op":"open","url":"prism://…"}          opens a link of the app
    ///     {"op":"ask","text":"Hi"}                 the Ask Prism action
    ///     {"op":"quit"}                               quits, as ⌘Q does
    ///     {"op":"stats"}                              memory and launch time
    ///
    /// `window` chooses a window by its index in the tree.
    @MainActor
    final class AutomationServer {
        private let app: AppModel
        private let path: String
        private var opened: [String] = []

        init(app: AppModel, path: String) {
            self.app = app
            self.path = path
            ControlRegistry.shared.isOn = true
            LinkOpener.opened = { [weak self] in self?.opened.append($0.absoluteString) }
        }

        func start() {
            unlink(path)
            let server = socket(AF_UNIX, SOCK_STREAM, 0)
            var address = sockaddr_un()
            address.sun_family = sa_family_t(AF_UNIX)
            let length = MemoryLayout.size(ofValue: address.sun_path)
            precondition(path.utf8.count < length, "The automation socket's path is too long.")
            withUnsafeMutableBytes(of: &address.sun_path) { $0.copyBytes(from: path.utf8) }
            let size = socklen_t(MemoryLayout<sockaddr_un>.size)
            let bound = withUnsafePointer(to: &address) { $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { bind(server, $0, size) } }
            guard bound == 0, chmod(path, 0o600) == 0, listen(server, 4) == 0 else { return }
            Thread.detachNewThread { [self] in
                while case let client = accept(server, nil, nil), client >= 0 {
                    Thread.detachNewThread { Self.serve(client) { await self.answer($0) } }
                }
            }
        }

        private nonisolated static func serve(_ client: Int32, _ answer: @escaping @Sendable (Data) async -> Data) {
            let handle = FileHandle(fileDescriptor: client, closeOnDealloc: true)
            var buffer = Data()
            while case let data = handle.availableData, !data.isEmpty {
                buffer.append(data)
                while let end = buffer.firstIndex(of: 10) {
                    let line = Data(buffer[buffer.startIndex..<end])
                    buffer = Data(buffer[(end + 1)...])
                    let done = DispatchSemaphore(value: 0)
                    let result = Answer()
                    Task {
                        result.data = await answer(line)
                        done.signal()
                    }
                    done.wait()
                    try? handle.write(contentsOf: result.data + Data([10]))
                }
            }
        }

        private final class Answer: @unchecked Sendable { var data = Data() }

        private func answer(_ line: Data) async -> Data {
            var reply: [String: JSONValue]
            do {
                let request = try JSONDecoder().decode(JSONValue.self, from: line)
                reply = ["ok": .bool(true), "result": try await run(request)]
            } catch {
                reply = ["ok": .bool(false), "error": .string(error.localizedDescription)]
            }
            return try! JSONEncoder().encode(JSONValue.object(reply))
        }

        private func fail(_ message: String) -> RuntimeError { RuntimeError(message: message) }

        private func run(_ request: JSONValue) async throws -> JSONValue {
            let id = request["id"]?.string ?? ""
            switch request["op"]?.string {
            case "tree": return tree
            case "press":
                if let control = try control(id, request) {
                    guard control.isEnabled else { throw fail("\(id) is disabled") }
                    guard let press = control.press else { throw fail("\(id) can't be pressed") }
                    press()
                } else if !windows.contains(where: { transcript(of: $0)?.perform(id) == true }) {
                    throw fail("Nothing has the id \(id)")
                }
            case "fill":
                guard let control = try control(id, request) else { throw fail("Nothing has the id \(id)") }
                guard control.isEnabled, let fill = control.fill else { throw fail("\(id) can't be filled") }
                fill(request["text"]?.string ?? "")
            case "key": try type(request["key"]?.string ?? "", in: window(request))
            case "close": windows.filter { $0.title == request["title"]?.string }.forEach { $0.close() }
            case "copy-table": guard windows.contains(where: { transcript(of: $0)?.copyLastTable() == true }) else { throw fail("There is no table") }
            case "clipboard": return .string(Clipboard.board.string(forType: .tabularText) ?? Clipboard.board.string(forType: .string) ?? "")
            case "drop":
                guard let path = request["path"]?.string, let model = app.currentWindow?.model else { throw fail("Nothing to drop") }
                model.composer.add([URL(filePath: path)])
            case "open": if let link = URL(string: request["url"]?.string ?? "").flatMap(AppLink.init) { app.open(link) } else { throw fail("This link opens nothing") }
            case "ask": return .string(try await app.ask(request["text"]?.string ?? ""))
            case "quit": NSApp.terminate(nil)
            case "menus": return .array((NSApp.mainMenu?.items ?? []).map(describe))
            case "command": guard AppCommand.run(AppCommand.all.first { $0.title == id }?.id ?? id, app) else { throw fail("The command \(id) is not available") }
            case "wait": try await wait(for: request)
            case "snapshot":
                guard let window = try window(request), let data = WindowPicture.take(window), let path = request["path"]?.string else { throw fail("No picture") }
                try data.write(to: URL(filePath: path))
            case "stats": return ["memory": .number(Double(Stats.memory)), "launch": .number(Stats.launch ?? -1), "cpu": .number(Stats.processorTime)]
            case "resize":
                try window(request)?.setContentSize(NSSize(width: request["width"]?.number ?? 1080, height: request["height"]?.number ?? 760))
            default: throw fail("Unknown request")
            }
            await Task.yield()
            return .null
        }

        // MARK: Windows

        private var windows: [NSWindow] {
            let main = app.windows.compactMap(\.window)
            let panel = [app.quickAsk.window, app.quickAsk.openSheet].compactMap { $0 }.filter(\.isVisible)
            return main + app.uiWindows.compactMap(\.window) + panel + app.windows.compactMap(\.openSheet) + [SettingsWindowController.window].compactMap { $0 }.filter(\.isVisible)
        }

        private func window(_ request: JSONValue) throws -> NSWindow? {
            guard let index = request["window"]?.number.map({ Int($0) }) else { return windows.last }
            guard windows.indices.contains(index) else { throw fail("There is no window \(index)") }
            return windows[index]
        }

        /// The control in the given window, or in the newest window that has it.
        private func control(_ id: String, _ request: JSONValue) throws -> ControlRegistry.Control? {
            let list = request["window"] == nil ? windows.reversed() : [try window(request)].compactMap { $0 }
            let found = list.flatMap { ControlRegistry.shared.controls(in: $0).reversed() }.filter { $0.id == id && ($0.press != nil || $0.fill != nil) }
            return found.first(where: \.isEnabled) ?? found.first
        }

        private func transcript(of window: NSWindow) -> TranscriptView? {
            (window.windowController as? MainWindowController)?.transcript ?? (window.windowController as? QuickAskController)?.chat.transcript
                ?? (window.windowController as? GeneratedUIWindowController)?.transcript
        }

        // MARK: Reading

        private var tree: JSONValue {
            ["windows": .array(windows.map(describe)), "opened": .array(opened.map(JSONValue.string)), "state": .string(MenuBarItem.state(app)),
             "signals": .array(app.signals.log.map { ["kind": .string($0.kind.rawValue), "thread": .string($0.thread), "text": .string($0.text)] }),
             "active": .bool((NSApp as? PrismApplication)?.isInFront ?? false), "onDisplay": .bool(isOnDisplay)]
        }

        private var isOnDisplay: Bool { NSApp.windows.contains { window in window.isVisible && NSScreen.screens.contains { $0.frame.intersects(window.frame) } } }

        private func describe(_ window: NSWindow) -> JSONValue {
            let controls = ControlRegistry.shared.controls(in: window).map { control -> JSONValue in
                var fields: [String: JSONValue] = ["id": .string(control.id), "label": .string(control.label)]
                if let value = control.value { fields["value"] = .string(value) }
                if !control.isEnabled { fields["disabled"] = .bool(true) }
                if control.press == nil, control.fill == nil { fields["readOnly"] = .bool(true) }
                if !control.isInView { fields["outOfView"] = .bool(true) }
                return .object(fields)
            }
            let rows = transcript(of: window)?.descriptions.map { row -> JSONValue in
                ["id": .string(row.id), "speaker": .string(row.speaker), "text": .string(row.text), "visible": .bool(row.isVisible),
                 "actions": .array(row.actions.map { ["id": .string($0.id), "label": .string($0.label)] })]
            }
            return ["title": .string(window.title), "subtitle": .string(window.subtitle), "controls": .array(controls), "rows": .array(rows ?? [])]
        }

        private func describe(_ item: NSMenuItem) -> JSONValue {
            item.submenu?.update()
            var key = ""
            if !item.keyEquivalent.isEmpty { key = Shortcut(item.keyEquivalent, item.keyEquivalentModifierMask).text }
            return ["title": .string(item.title), "key": .string(key), "items": .array((item.submenu?.items ?? []).filter { !$0.isSeparatorItem && !$0.isHidden }.map(describe))]
        }

        /// Waits for a text, or for a control by its id, or for either to go away.
        private func wait(for request: JSONValue) async throws {
            let limit = ContinuousClock.now + .seconds(request["seconds"]?.number ?? 5)
            let isGone = request["gone"]?.bool == true
            while true {
                if isShown(request) != isGone { return }
                guard ContinuousClock.now < limit else { throw fail("Not \(isGone ? "gone" : "shown") in time: \(request["text"]?.string ?? request["id"]?.string ?? "")") }
                try await Task.sleep(for: .milliseconds(15))
            }
        }

        private func isShown(_ request: JSONValue) -> Bool {
            windows.contains { window in
                let controls = ControlRegistry.shared.controls(in: window)
                if let id = request["id"]?.string {
                    let value = request["value"]?.string
                    return controls.contains { $0.id == id && (value == nil || $0.value == value) && (request["enabled"]?.bool != true || $0.isEnabled) }
                }
                guard let text = request["text"]?.string else { return false }
                return window.title.contains(text) || controls.contains { $0.label.contains(text) || $0.value?.contains(text) == true }
                    || transcript(of: window)?.descriptions.contains { $0.text.contains(text) || $0.actions.contains { $0.label.contains(text) } } == true
            }
        }

        // MARK: Keys

        private func type(_ text: String, in window: NSWindow?) throws {
            guard let window, let key = Shortcut(text: text) else { throw fail("\(text) is not a key") }
            let characters = key.modifiers.contains(.shift) ? key.key.uppercased() : key.key
            guard let event = NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: key.modifiers, timestamp: ProcessInfo.processInfo.systemUptime,
                                               windowNumber: window.windowNumber, context: nil, characters: characters, charactersIgnoringModifiers: key.key,
                                               isARepeat: false, keyCode: key.keyCode ?? 0)
            else { throw fail("\(text) is not a key") }
            if key.modifiers.contains(.command), window.performKeyEquivalent(with: event) || NSApp.mainMenu?.performKeyEquivalent(with: event) == true { return }
            window.sendEvent(event)
        }
    }
#endif
