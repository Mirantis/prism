import XCTest

@MainActor
final class PermissionTests: PrismUITestCase {
    func testAReplyWhileThePersonIsInAnotherAppShowsANotificationThatOpensIt() {
        // The scripted model holds this answer for a few seconds.
        send("take your time")
        finder.activate()
        // macOS asks once whether Prism can send notifications.
        let question = notificationCenter.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS[c] 'Prism'")).firstMatch
        wait(question, "macOS shows nothing for Prism.", seconds: 30)
        let options = notificationCenter.descendants(matching: .any).matching(NSPredicate(format: "label == 'Options' OR title == 'Options'")).firstMatch
        question.hover()
        if options.waitForExistence(timeout: 5) {
            options.click()
            notificationCenter.menuItems["Allow"].firstMatch.click()
        }
        let reply = notificationCenter.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS 'All 412 tests passed' OR value CONTAINS 'All 412 tests passed'")).firstMatch
        wait(reply, "The reply has no notification.", seconds: 30)
        reply.click()
        XCTAssertTrue(prism.wait(for: .runningForeground, timeout: 10), "A click on the notification did not open Prism.")
    }

    func testARefusedMicrophoneIsSaidInWords() {
        prism.resetAuthorizationStatus(for: .microphone)
        prism.buttons["dictate"].firstMatch.click()
        let refuse = permissions.buttons.matching(NSPredicate(format: "label BEGINSWITH 'Don' OR title BEGINSWITH 'Don'")).firstMatch
        wait(refuse, "macOS did not ask for the microphone.")
        refuse.click()
        let words = prism.staticTexts.matching(NSPredicate(format: "label CONTAINS[c] 'microphone' OR value CONTAINS[c] 'microphone'")).firstMatch
        wait(words, "The app does not say why it cannot listen.")
    }
}
