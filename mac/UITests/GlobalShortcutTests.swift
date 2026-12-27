import XCTest

@MainActor
final class GlobalShortcutTests: PrismUITestCase {
    override var settings: [String: Any] { ["sounds": false, "quickAskShortcut": "ctrl+opt+space"] }

    func testTheShortcutOpensQuickAskFromAnotherApp() {
        let count = prism.textViews.matching(identifier: "composer").count
        finder.activate()
        finder.typeKey(.space, modifierFlags: [.control, .option])
        let opened = NSPredicate { [prism] _, _ in prism.textViews.matching(identifier: "composer").count > count }
        wait(for: [expectation(for: opened, evaluatedWith: nil)], timeout: 10)
    }
}
