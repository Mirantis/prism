import XCTest

/// Opens the app in a visible window, with settings and data of its own. `npm run test:ui:mac` gives it the runtime.
@MainActor
class PrismUITestCase: XCTestCase {
    let prism = XCUIApplication()
    let finder = XCUIApplication(bundleIdentifier: "com.apple.finder")
    /// Shows the notifications and the question whether an app can send them.
    let notificationCenter = XCUIApplication(bundleIdentifier: "com.apple.notificationcenterui")
    /// Shows the question whether an app can use the microphone.
    let permissions = XCUIApplication(bundleIdentifier: "com.apple.UserNotificationCenter")
    /// The app's own settings, under `mac` in the settings file.
    var settings: [String: Any] { ["sounds": false] }

    override func setUp() async throws {
        continueAfterFailure = false
        let environment = ProcessInfo.processInfo.environment
        let address = try XCTUnwrap(environment["PRISM_HTTP_URL"], "Run these tests with `npm run test:ui:mac`.")
        let folder = URL(filePath: try XCTUnwrap(environment["PRISM_TEST_FOLDER"])).appending(path: UUID().uuidString)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let file = folder.appending(path: "settings.json")
        try JSONSerialization.data(withJSONObject: ["mac": settings]).write(to: file)
        prism.launchArguments = ["--show"]
        prism.launchEnvironment = ["PRISM_HTTP_URL": address, "PRISM_SETTINGS": file.path, "PRISM_APP_DATA": folder.path]
        prism.launch()
        XCTAssertTrue(composer.waitForExistence(timeout: 20))
    }

    override func tearDown() async throws { prism.terminate() }

    var composer: XCUIElement { prism.windows.textViews["composer"].firstMatch }
    var menuBarItem: XCUIElement { prism.statusItems.firstMatch }

    func send(_ text: String) {
        composer.click()
        composer.typeText(text)
        composer.typeKey(.return, modifierFlags: [])
    }

    func wait(_ element: XCUIElement, _ message: String, seconds: TimeInterval = 20) {
        XCTAssertTrue(element.waitForExistence(timeout: seconds), message)
    }
}
