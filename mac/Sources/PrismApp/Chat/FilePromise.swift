import AppKit
import PrismRuntime
import UniformTypeIdentifiers

/// An attachment that the person drags out of a conversation. The file is written where it is dropped.
final class FilePromise: NSObject, NSFilePromiseProviderDelegate {
    private let file: Attachment
    private let client: RuntimeClient

    init(_ file: Attachment, client: RuntimeClient) { (self.file, self.client) = (file, client) }

    @MainActor static func provider(_ file: Attachment, client: RuntimeClient) -> NSFilePromiseProvider {
        let promise = FilePromise(file, client: client)
        let type = UTType(filenameExtension: (file.filename as NSString).pathExtension) ?? .data
        let provider = NSFilePromiseProvider(fileType: type.identifier, delegate: promise)
        // The provider keeps no strong reference to its delegate.
        provider.userInfo = promise
        return provider
    }

    func filePromiseProvider(_ provider: NSFilePromiseProvider, fileNameForType type: String) -> String { file.filename.replacing("/", with: ":") }

    func filePromiseProvider(_ provider: NSFilePromiseProvider, writePromiseTo url: URL, completionHandler: @escaping @Sendable ((any Error)?) -> Void) {
        Task { [file, client] in
            do {
                try FileManager.default.copyItem(at: await FileCache.shared.file(file, from: client), to: url)
                completionHandler(nil)
            } catch { completionHandler(error) }
        }
    }
}
