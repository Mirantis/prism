import Foundation
import PrismRuntime

/// A value that a setting can hold.
protocol SettingValue: Sendable, Equatable {
    init?(json: JSONValue)
    var json: JSONValue { get }
}

extension Bool: SettingValue {
    init?(json: JSONValue) { guard let value = json.bool else { return nil }; self = value }
    var json: JSONValue { .bool(self) }
}

extension Double: SettingValue {
    init?(json: JSONValue) { guard let value = json.number else { return nil }; self = value }
    var json: JSONValue { .number(self) }
}

extension String: SettingValue {
    init?(json: JSONValue) { guard let value = json.string else { return nil }; self = value }
    var json: JSONValue { .string(self) }
}

extension [String]: SettingValue {
    init?(json: JSONValue) { guard let list = json.array else { return nil }; self = list.compactMap(\.string) }
    var json: JSONValue { .array(map(JSONValue.string)) }
}

extension [String: String]: SettingValue {
    init?(json: JSONValue) { guard let object = json.object else { return nil }; self = object.compactMapValues(\.string) }
    var json: JSONValue { .object(mapValues(JSONValue.string)) }
}

/// One of a few named choices. A name that this version does not know counts as not set.
protocol SettingChoice: SettingValue, CaseIterable, Hashable, RawRepresentable where RawValue == String {
    var title: String { get }
}

extension SettingChoice {
    init?(json: JSONValue) {
        guard let value = json.string.flatMap(Self.init(rawValue:)) else { return nil }
        self = value
    }
    var json: JSONValue { .string(rawValue) }
}

struct Setting<Value: SettingValue>: Sendable {
    let key: String
    let standard: Value
    /// A shared setting is outside the `mac` key, so the terminal UI has it too.
    let isShared: Bool

    init(_ key: String, _ standard: Value, shared: Bool = false) {
        self.key = key
        self.standard = standard
        isShared = shared
    }
}
