import Foundation
import PrismRuntime
import SQLite3

/// The app's own data on this Mac: drafts, messages not sent yet, a copy of the recent conversations and
/// reading positions. The runtime keeps everything else.
public actor LocalStore {
    private var database: OpaquePointer?

    /// `nil` keeps the data in memory, for tests.
    public init(file: URL?) {
        if let file { try? FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true) }
        var handle: OpaquePointer?
        guard sqlite3_open_v2(file?.path(percentEncoded: false) ?? ":memory:", &handle, SQLITE_OPEN_READWRITE | SQLITE_OPEN_CREATE | SQLITE_OPEN_FULLMUTEX, nil) == SQLITE_OK else { return }
        sqlite3_exec(handle, """
            PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL;
            CREATE TABLE IF NOT EXISTS entries (scope TEXT NOT NULL, key TEXT NOT NULL, value BLOB NOT NULL, updated REAL NOT NULL, PRIMARY KEY (scope, key)) WITHOUT ROWID;
            """, nil, nil, nil)
        database = handle
    }

    isolated deinit { sqlite3_close_v2(database) }

    public enum Scope: String, Sendable { case draft, outbox, conversation, position, threads, state }

    public func set<T: Encodable & Sendable>(_ value: T?, _ key: String, in scope: Scope) {
        guard let value, let data = try? Wire.encoder().encode(value) else { return remove(key, in: scope) }
        run("INSERT INTO entries (scope, key, value, updated) VALUES (?1, ?2, ?3, ?4) ON CONFLICT DO UPDATE SET value = ?3, updated = ?4") { statement in
            bind(scope, key, statement)
            _ = data.withUnsafeBytes { sqlite3_bind_blob(statement, 3, $0.baseAddress, Int32($0.count), Self.copies) }
            sqlite3_bind_double(statement, 4, Date().timeIntervalSince1970)
            sqlite3_step(statement)
        }
    }

    /// Changes a value in one step, so no other write comes between.
    public func change<T: Codable & Sendable>(_ key: String, in scope: Scope, from empty: T, _ body: @Sendable (inout T) -> Void) {
        var value = get(T.self, key, in: scope) ?? empty
        body(&value)
        set(value, key, in: scope)
    }

    public func get<T: Decodable & Sendable>(_ type: T.Type, _ key: String, in scope: Scope) -> T? {
        var result: T?
        run("SELECT value FROM entries WHERE scope = ?1 AND key = ?2") { statement in
            bind(scope, key, statement)
            if sqlite3_step(statement) == SQLITE_ROW { result = decode(type, statement, column: 0) }
        }
        return result
    }

    /// Every value of a scope by its key.
    public func all<T: Decodable & Sendable>(_ type: T.Type, in scope: Scope) -> [String: T] {
        var result: [String: T] = [:]
        run("SELECT value, key FROM entries WHERE scope = ?1") { statement in
            sqlite3_bind_text(statement, 1, scope.rawValue, -1, Self.copies)
            while sqlite3_step(statement) == SQLITE_ROW {
                guard let key = sqlite3_column_text(statement, 1) else { continue }
                result[String(cString: key)] = decode(type, statement, column: 0)
            }
        }
        return result
    }

    public func remove(_ key: String, in scope: Scope) {
        run("DELETE FROM entries WHERE scope = ?1 AND key = ?2") { statement in
            bind(scope, key, statement)
            sqlite3_step(statement)
        }
    }

    /// Keeps the newest entries of a scope.
    public func trim(_ scope: Scope, to count: Int) {
        run("DELETE FROM entries WHERE scope = ?1 AND key NOT IN (SELECT key FROM entries WHERE scope = ?1 ORDER BY updated DESC LIMIT ?2)") { statement in
            sqlite3_bind_text(statement, 1, scope.rawValue, -1, Self.copies)
            sqlite3_bind_int(statement, 2, Int32(count))
            sqlite3_step(statement)
        }
    }

    private static let copies = unsafeBitCast(-1, to: sqlite3_destructor_type.self)

    private func run(_ sql: String, _ body: (OpaquePointer) -> Void) {
        var statement: OpaquePointer?
        guard sqlite3_prepare_v2(database, sql, -1, &statement, nil) == SQLITE_OK, let statement else { return }
        body(statement)
        sqlite3_finalize(statement)
    }

    private func bind(_ scope: Scope, _ key: String, _ statement: OpaquePointer) {
        sqlite3_bind_text(statement, 1, scope.rawValue, -1, Self.copies)
        sqlite3_bind_text(statement, 2, key, -1, Self.copies)
    }

    private func decode<T: Decodable>(_ type: T.Type, _ statement: OpaquePointer, column: Int32) -> T? {
        guard let bytes = sqlite3_column_blob(statement, column) else { return nil }
        let data = Data(bytes: bytes, count: Int(sqlite3_column_bytes(statement, column)))
        return try? Wire.decoder().decode(type, from: data)
    }
}
