import SwiftUI

struct NotificationsPane: View {
    let app: AppModel

    var body: some View {
        let store = app.settings
        Form {
            Section("Notify me when") {
                SettingToggle(store, Settings.notifyReply, "A reply is ready")
                SettingToggle(store, Settings.notifyQuestion, "The agent asks something")
                SettingToggle(store, Settings.notifyFailure, "Something failed")
                SettingToggle(store, Settings.notifyScheduled, "A heartbeat or a task sends a message")
            }
            Section {
                SettingToggle(store, Settings.dockBadge, "Show a badge in the Dock", note: "Counts the conversations that wait for you.")
                SettingToggle(store, Settings.sounds, "Play sounds")
                SettingSlider(store, Settings.soundVolume, "Volume", 0.1...1, step: 0.1) { "\(Int(($0 * 100).rounded())) %" }.disabled(!store[Settings.sounds])
            }
        }
    }
}
