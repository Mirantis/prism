import Foundation
import PrismRuntime

/// What a view in the transcript shows. The app makes the view.
public enum SlotContent: Sendable, Hashable {
    case image(Attachment)
    /// An image inside an extension page's data.
    case dataImage(url: String, alt: String)
    case chart(GeneratedUI.Chart)
    /// Buttons of a UI. `pressed` is the element that somebody pressed.
    case buttons(ui: String, [UIButton], pressed: String?)
    case question(QuestionCard)
    case signIn(CodingAgentSignInRequest)
    case help(ComputerHelp)
    case working(queued: Bool)

    public struct UIButton: Sendable, Hashable {
        public let element: String
        public let label: String
        public let style: String?
        public let url: URL?
    }
}
