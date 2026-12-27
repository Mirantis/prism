import PrismUI
import SwiftUI

extension SettingsStore {
    func binding<Value>(_ setting: Setting<Value>) -> Binding<Value> { Binding { self[setting] } set: { self[setting] = $0 } }
}

/// A title with a sentence under it.
struct SettingLabel: View {
    let title: String
    let note: String?
    @Environment(\.theme) private var theme

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(title)
            if let note { Text(note).font(.callout).foregroundStyle(theme.secondary.color).fixedSize(horizontal: false, vertical: true) }
        }
    }
}

/// A switch with a name for tests.
struct NamedToggle: View {
    let id: String
    let title: String
    var note: String?
    @Binding var isOn: Bool

    var body: some View {
        Toggle(isOn: $isOn) { SettingLabel(title: title, note: note).frame(maxWidth: .infinity, alignment: .leading) }
            .control(id, title, value: isOn ? "on" : "off", press: { isOn.toggle() })
    }
}

struct SettingToggle: View {
    let store: SettingsStore
    let setting: Setting<Bool>
    let title: String
    var note: String?

    init(_ store: SettingsStore, _ setting: Setting<Bool>, _ title: String, note: String? = nil) {
        (self.store, self.setting, self.title, self.note) = (store, setting, title, note)
    }

    var body: some View { NamedToggle(id: "setting:" + setting.key, title: title, note: note, isOn: store.binding(setting)) }
}

/// A choice from a list, with a name for tests.
struct NamedPicker<Value: Hashable>: View {
    let id: String
    let title: String
    var note: String?
    @Binding var selection: Value
    let choices: [(value: Value, title: String)]

    var body: some View {
        Picker(selection: $selection) {
            ForEach(choices, id: \.value) { Text($0.title).tag($0.value) }
        } label: { SettingLabel(title: title, note: note) }
            .control(id, title, value: choices.first { $0.value == selection }?.title, fill: { text in
                if let choice = choices.first(where: { $0.title == text }) { selection = choice.value }
            })
    }
}

struct SettingPicker<Value: SettingChoice>: View {
    let store: SettingsStore
    let setting: Setting<Value>
    let title: String
    var note: String?

    init(_ store: SettingsStore, _ setting: Setting<Value>, _ title: String, note: String? = nil) {
        (self.store, self.setting, self.title, self.note) = (store, setting, title, note)
    }

    var body: some View {
        NamedPicker(id: "setting:" + setting.key, title: title, note: note, selection: store.binding(setting), choices: Value.allCases.map { ($0, $0.title) })
    }
}

struct SettingSlider: View {
    let store: SettingsStore
    let setting: Setting<Double>
    let title: String
    let range: ClosedRange<Double>
    let step: Double
    let format: (Double) -> String

    init(_ store: SettingsStore, _ setting: Setting<Double>, _ title: String, _ range: ClosedRange<Double>, step: Double, format: @escaping (Double) -> String) {
        (self.store, self.setting, self.title, self.range, self.step, self.format) = (store, setting, title, range, step, format)
    }

    var body: some View {
        LabeledContent(title) {
            HStack(spacing: 10) {
                // Ticks for each step crowd a long slider, so the value is rounded here instead.
                Slider(value: Binding { store[setting] } set: { store[setting] = ($0 / step).rounded() * step }, in: range).frame(width: 180)
                    .accessibilityLabel(title).accessibilityValue(format(store[setting]))
                Text(format(store[setting])).monospacedDigit().frame(width: 58, alignment: .trailing)
            }
        }
        .control("setting:" + setting.key, title, value: format(store[setting]), fill: { if let value = Double($0) { store[setting] = min(max(value, range.lowerBound), range.upperBound) } })
    }
}

/// A text setting, written when the person ends the edit.
struct NamedField: View {
    let id: String
    let title: String
    var note: String?
    var prompt = ""
    let value: String
    let save: (String) -> Void
    @State private var text = ""
    @FocusState private var isFocused: Bool

    var body: some View {
        TextField(text: $text, prompt: Text(prompt)) { SettingLabel(title: title, note: note) }
            .focused($isFocused)
            .onAppear { text = value }
            .onChange(of: value) { text = value }
            .onSubmit(commit)
            .onChange(of: isFocused) { if !isFocused { commit() } }
            .control(id, title, value: value, fill: { text = $0; commit() })
    }

    private func commit() {
        let next = text.trimmingCharacters(in: .whitespacesAndNewlines)
        if next != value { save(next) }
    }
}
