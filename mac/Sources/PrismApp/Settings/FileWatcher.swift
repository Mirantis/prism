import CoreServices
import Foundation

/// Reports changes to a file, or to what is in a folder. It watches the folder that holds a file, since most programs
/// replace a file and do not write into it.
@MainActor
final class FileWatcher {
    private var stream: FSEventStreamRef?
    private let changed: @MainActor () -> Void
    private let isWatched: @MainActor (String) -> Bool

    convenience init(file: URL, _ changed: @escaping @MainActor () -> Void) {
        // The file can be a link to one in another folder.
        let files = Set([file, file.resolvingSymlinksInPath()].map { Self.realPath($0.deletingLastPathComponent()) + "/" + $0.lastPathComponent })
        self.init(Set(files.map { ($0 as NSString).deletingLastPathComponent }), changed) { files.contains($0) }
    }

    convenience init(folder: URL, _ changed: @escaping @MainActor () -> Void) {
        let path = Self.realPath(folder)
        self.init([path], changed) { _ in true }
    }

    /// macOS reports the path without links. A folder that is not there yet has the path that it was given.
    private static func realPath(_ folder: URL) -> String {
        let path = folder.path(percentEncoded: false)
        guard let real = realpath(path, nil) else { return path.count > 1 && path.hasSuffix("/") ? String(path.dropLast()) : path }
        defer { free(real) }
        return String(cString: real)
    }

    private init(_ folders: Set<String>, _ changed: @escaping @MainActor () -> Void, isWatched: @escaping @MainActor (String) -> Bool) {
        (self.changed, self.isWatched) = (changed, isWatched)
        var context = FSEventStreamContext(version: 0, info: Unmanaged.passUnretained(self).toOpaque(), retain: nil, release: nil, copyDescription: nil)
        let callback: FSEventStreamCallback = { _, info, count, paths, flags, _ in
            let watcher = Unmanaged<FileWatcher>.fromOpaque(info!).takeUnretainedValue()
            let paths = unsafeBitCast(paths, to: NSArray.self) as? [String] ?? []
            // When too much happens at once, macOS names only the folder.
            let isIncomplete = (0..<count).contains { flags[$0] & UInt32(kFSEventStreamEventFlagMustScanSubDirs) != 0 }
            MainActor.assumeIsolated { if isIncomplete || paths.contains(where: watcher.isWatched) { watcher.changed() } }
        }
        // A stream reports what is below the folder too.
        stream = FSEventStreamCreate(nil, callback, &context, Array(folders) as CFArray, FSEventStreamEventId(kFSEventStreamEventIdSinceNow), 0.1,
                                     FSEventStreamCreateFlags(kFSEventStreamCreateFlagNoDefer | kFSEventStreamCreateFlagFileEvents | kFSEventStreamCreateFlagUseCFTypes))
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
