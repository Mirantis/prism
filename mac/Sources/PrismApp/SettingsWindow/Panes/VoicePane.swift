import PrismVoice
import SwiftUI

struct VoicePane: View {
    let app: AppModel
    @State private var devices = AudioDevices.current()

    var body: some View {
        Form {
            Section {
                picker(Settings.microphone, "Microphone", devices.inputs)
                picker(Settings.speaker, "Speaker", devices.outputs)
            } footer: { Text("macOS asks for the microphone the first time you talk to Prism.").foregroundStyle(.secondary) }
        }
        .task { for await _ in AudioDevices.changes { devices = .current() } }
    }

    private func picker(_ setting: Setting<String>, _ title: String, _ list: [AudioDevice]) -> some View {
        let chosen = app.settings[setting]
        let isMissing = !chosen.isEmpty && !list.contains { $0.id == chosen }
        return NamedPicker(id: "setting:" + setting.key, title: title, selection: app.settings.binding(setting),
                           choices: [("", "Follow the Mac")] + list.map { ($0.id, $0.name) } + (isMissing ? [(chosen, "Not connected")] : []))
    }
}
