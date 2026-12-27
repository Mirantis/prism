import PrismUI
import SwiftUI

struct QuickAskPane: View {
    let app: AppModel

    var body: some View {
        let store = app.settings
        Form {
            Section {
                LabeledContent {
                    ShortcutField(id: "setting:quickAskShortcut", shortcut: Shortcut(text: store[Settings.quickAskShortcut])) { store[Settings.quickAskShortcut] = $0?.text ?? "" }
                } label: { SettingLabel(title: "Shortcut", note: "Opens Quick Ask from any app.") }
                SettingToggle(store, Settings.quickAskClosesOnBlur, "Close when you click elsewhere")
                SettingToggle(store, Settings.hideInScreenSharing, "Hide during screen sharing")
            }
            Section("Position") {
                SettingPicker(store, Settings.quickAskDisplay, "Open on")
                SettingPicker(store, Settings.quickAskPosition, "Position")
                SettingSlider(store, Settings.quickAskWidth, "Width", 420...1200, step: 10) { "\(Int($0)) pt" }
                SettingSlider(store, Settings.quickAskHeight, "Height", 240...1000, step: 10) { "\(Int($0)) pt" }
            }
        }
    }
}
