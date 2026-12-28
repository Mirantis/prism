import Foundation
import PrismRuntime
import PrismText
import Testing

@testable import PrismChat

func message(_ id: String, _ seconds: Double, _ role: MessageRole = .agent, _ text: String = "text", sender: String? = nil) -> Message {
    Message(id: id, threadId: "t", role: role, content: text, createdAt: Date(timeIntervalSince1970: 1_800_000_000 + seconds), senderId: sender)
}

@MainActor
@Suite struct ConversationTests {
    private func shown(_ conversation: Conversation, _ pending: [PendingMessage] = []) -> [String] {
        conversation.rows(pending: pending, viewer: nil).map(\.id).filter { !$0.hasPrefix("day-") }
    }

    @Test func keepsMessagesInOrderWhateverOrderTheyArriveIn() {
        let conversation = Conversation(id: "t")
        for item in [message("c", 3), message("a", 1), message("b2", 2), message("b1", 2)] { conversation.upsert(item) }
        #expect(conversation.messages.map(\.id) == ["a", "b1", "b2", "c"])
        conversation.upsert(message("a", 1, .agent, "edited"))
        #expect(conversation.messages.map(\.content) == ["edited", "text", "text", "text"])
    }

    @Test func aNoteStaysAfterTheMessageItFollowed() {
        let conversation = Conversation(id: "t")
        conversation.addNote("first")
        conversation.upsert(message("a", 1))
        conversation.addNote("second")
        conversation.upsert(message("b", 2))
        #expect(shown(conversation) == ["note-1", "a", "note-2", "b"])
    }

    @Test func aNoteAfterAMessageThatIsNotShownIsKept() {
        let conversation = Conversation(id: "t")
        conversation.upsert(message("a", 1, .agent, ""))
        conversation.addNote("kept")
        #expect(shown(conversation) == ["note-1"])
    }

    @Test func pendingMessagesStayLastUntilTheyAreStored() {
        let conversation = Conversation(id: "t")
        let mine = message("mine", -500, .user)
        conversation.upsert(message("a", 1))
        #expect(shown(conversation, [PendingMessage(message: mine)]) == ["a", "mine"])
        conversation.upsert(mine)
        #expect(shown(conversation, [PendingMessage(message: mine)]) == ["mine", "a"])
    }

    @Test func aReloadKeepsOlderPagesThatJoinUp() {
        let conversation = Conversation(id: "t")
        conversation.load((10..<20).map { message("m\($0)", Double($0)) }, hasOlder: true)
        conversation.prepend((0..<10).map { message("m\($0)", Double($0)) }, hasOlder: false)
        conversation.load((15..<25).map { message("m\($0)", Double($0)) }, hasOlder: true)
        #expect(conversation.messages.count == 25)
        #expect(!conversation.hasOlder)
        conversation.load((90..<95).map { message("m\($0)", Double($0)) }, hasOlder: true)
        #expect(conversation.messages.count == 5)
        #expect(conversation.hasOlder)
    }

    @Test func anEditOfAMessageThatIsNotLoadedLeavesNoGap() {
        let conversation = Conversation(id: "t")
        conversation.load((50..<100).map { message("m\($0)", Double($0)) }, hasOlder: true)
        conversation.upsert(message("m10", 10, .agent, "edited"))
        #expect(conversation.messages.first?.id == "m50")
        conversation.upsert(message("m50", 50, .agent, "edited"))
        #expect(conversation.messages.first?.content == "edited")
        conversation.prepend((0..<50).map { message("m\($0)", Double($0)) }, hasOlder: false)
        #expect(conversation.messages.map(\.id) == (0..<100).map { "m\($0)" })
    }

    @Test func longConversationsLetTheOldestMessagesGo() {
        let conversation = Conversation(id: "t")
        for index in 0..<Conversation.longest + 10 { conversation.upsert(message("m\(index)", Double(index))) }
        #expect(conversation.messages.count == Conversation.longest)
        #expect(conversation.messages[0].id == "m10")
        #expect(conversation.hasOlder)
    }

    @Test func otherPeoplesMessagesAreNotThisPersons() {
        let ada = Viewer(id: "ada", name: "Ada")
        #expect(Conversation.side(of: message("a", 1, .user, sender: "ada"), viewer: ada) == .own)
        #expect(Conversation.side(of: message("a", 1, .user, sender: "grace"), viewer: ada) == .other("grace"))
        #expect(Conversation.side(of: message("a", 1, .user, sender: "grace"), viewer: nil) == .own)
        #expect(Conversation.side(of: message("a", 1), viewer: ada) == .agent)
    }

    /// The cases that the web UI's tests read too.
    private struct Shared: Decodable {
        struct Group: Decodable { let createdAt: String; let group: String }
        struct Groups: Decodable { let now: String; let cases: [Group] }
        struct Name: Decodable { let title: String?; let workspaceRoot: String?; let name: String }
        let threadGroup: Groups
        let threadName: [Name]
    }

    @Test func groupsAndNamesConversationsAsTheWebDoes() throws {
        let file = URL(filePath: #filePath).appending(path: "../../../../web/src/lib/shared-cases.json").standardized
        let shared = try JSONDecoder().decode(Shared.self, from: Data(contentsOf: file))
        let local = Date.ISO8601FormatStyle(timeZone: .current).year().month().day().dateSeparator(.dash).time(includingFractionalSeconds: false)
        let now = try local.parse(shared.threadGroup.now)
        for item in shared.threadGroup.cases {
            let thread = ConversationThread(id: "t", title: nil, createdAt: try local.parse(item.createdAt))
            #expect(ThreadGroup.groups(of: [thread], now: now).first?.title.lowercased() == item.group.lowercased(), "\(item.createdAt)")
        }
        for item in shared.threadName {
            #expect(ConversationThread(id: "t", title: item.title, workspaceRoot: item.workspaceRoot, createdAt: now).displayName == item.name)
        }
    }
}
