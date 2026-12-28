import Foundation

/// A link that opens something in the app: `prism://conversation/<id>`, or `prism://new?text=…`, which fills the composer and sends nothing.
enum AppLink: Equatable {
    case conversation(String), new(text: String)

    init?(_ url: URL) {
        guard url.scheme?.lowercased() == "prism" else { return nil }
        switch url.host()?.lowercased() {
        case "conversation":
            let id = url.lastPathComponent
            guard UUID(uuidString: id) != nil else { return nil }
            self = .conversation(id.lowercased())
        case "new":
            let items = URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems
            self = .new(text: items?.first { $0.name == "text" }?.value ?? "")
        default: return nil
        }
    }

    static func url(of thread: String) -> URL { URL(string: "prism://conversation/" + thread)! }
}
