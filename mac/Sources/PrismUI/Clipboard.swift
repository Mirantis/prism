import AppKit

/// The clipboard that the app writes. A background run and a test have one of their own, so the person keeps theirs.
@MainActor
public enum Clipboard {
    public static var board: NSPasteboard = .general

    /// `rich` and `table` are the same text in a richer form, for the apps that read it.
    public static func copy(_ text: String, rich: Data? = nil, table: Bool = false) {
        board.clearContents()
        board.setString(text, forType: .string)
        if table { board.setString(text, forType: .tabularText) }
        if let rich { board.setData(rich, forType: .rtf) }
    }

    public static func copy(png: Data) {
        board.clearContents()
        board.setData(png, forType: .png)
    }
}
