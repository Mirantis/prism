import XCTest

@MainActor
final class MenuBarTests: PrismUITestCase {
    func testTheMenuShowsTheStateAndOpensTheApp() {
        wait(menuBarItem, "The menu bar has no Prism item.")
        wait(prism.statusItems["Prism, ready"], "The item does not say that the agent is ready.")
        // The app stays in the menu bar after its last window closes.
        prism.typeKey("w", modifierFlags: .command)
        XCTAssertTrue(prism.windows.firstMatch.waitForNonExistence(timeout: 5))
        XCTAssertNotEqual(prism.state, .notRunning)
        menuBarItem.click()
        for title in ["Quick Ask", "New Conversation", "Settings…", "Quit Prism"] { wait(menuBarItem.menuItems[title], "The menu has no \(title).") }
        menuBarItem.menuItems["Open Prism"].click()
        wait(composer, "Open Prism did not open a window.")
    }

    func testQuickAskOpensOverAnotherApp() {
        finder.activate()
        menuBarItem.click()
        menuBarItem.menuItems["Quick Ask"].click()
        // The panel takes the keyboard, so the words need no click.
        prism.typeText("How is the build?\r")
        let reply = NSPredicate(format: "value CONTAINS 'The build is green' OR label CONTAINS 'The build is green'")
        wait(prism.descendants(matching: .any).matching(reply).firstMatch, "The reply is not in the panel.")
    }
}
