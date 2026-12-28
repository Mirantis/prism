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

    override func setUp() async throws {
        continueAfterFailure = false
        let environment = ProcessInfo.processInfo.environment
        let address = try XCTUnwrap(environment["PRISM_HTTP_URL"], "Run these tests with `npm run test:ui:mac`.")
        // Xcode runs this process in a sandbox that writes no files outside it. The app makes its own data folder.
        let folder = URL(filePath: try XCTUnwrap(environment["PRISM_TEST_FOLDER"]))
        prism.launchArguments = ["--show"]
        prism.launchEnvironment = ["PRISM_HTTP_URL": address, "PRISM_SETTINGS": folder.appending(path: "settings.json").path,
                                   "PRISM_APP_DATA": folder.appending(path: UUID().uuidString).path]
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
