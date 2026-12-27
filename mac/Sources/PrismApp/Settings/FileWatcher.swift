import Foundation

/// Reports changes to a file or folder. It watches the folder that holds it too, since most programs replace a
/// file and do not write into it.
@MainActor
final class FileWatcher {
    private var stream: FSEventStreamRef?
    private let changed: @MainActor () -> Void

    init(_ url: URL, _ changed: @escaping @MainActor () -> Void) {
        self.changed = changed
        let folder = url.deletingLastPathComponent().resolvingSymlinksInPath().path
        let target = url.resolvingSymlinksInPath().deletingLastPathComponent().path
        var context = FSEventStreamContext(version: 0, info: Unmanaged.passUnretained(self).toOpaque(), retain: nil, release: nil, copyDescription: nil)
        let callback: FSEventStreamCallback = { _, info, _, _, _, _ in
            let watcher = Unmanaged<FileWatcher>.fromOpaque(info!).takeUnretainedValue()
            MainActor.assumeIsolated { watcher.changed() }
        }
        stream = FSEventStreamCreate(nil, callback, &context, Array(Set([folder, target])) as CFArray, FSEventStreamEventId(kFSEventStreamEventIdSinceNow), 0.1,
                                     FSEventStreamCreateFlags(kFSEventStreamCreateFlagNoDefer))
        guard let stream else { return }
        FSEventStreamSetDispatchQueue(stream, .main)
        FSEventStreamStart(stream)
    }

    isolated deinit {
        guard let stream else { return }
        FSEventStreamStop(stream)
        FSEventStreamInvalidate(stream)
        FSEventStreamRelease(stream)
    }
}
