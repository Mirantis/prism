import PrismRuntime

extension DeliverTo {
    /// Where messages go, in words. A channel that is no longer linked shows its ID.
    func sentence(_ ids: [String], _ linked: [ChannelMapping]) -> String {
        switch self {
        case .none: return "Sends no message"
        case .all: return "Sends to every channel"
        default:
            let names = ids.map { id in linked.first { $0.target == id }?.title ?? id }
            return "Sends to " + title + (names.isEmpty ? "" : ": " + names.joined(separator: ", "))
        }
    }
}

extension ChannelMapping {
    /// A Slack channel's name begins with a number sign. A Teams conversation's name stays as it is.
    var title: String { channelName.map { channelId == nil || $0.hasPrefix("#") ? $0 : "#" + $0 } ?? target }
}
