import PrismUI
import SwiftUI

struct InterfacePane: View {
    let app: AppModel

    var body: some View {
        let store = app.settings
        Form {
            Section {
                SettingPicker(store, Settings.appearance, "Appearance").pickerStyle(.segmented)
                ThemePicker(app: app, isLight: true)
                ThemePicker(app: app, isLight: false)
            } footer: { ThemeProblems(problems: app.catalog.problems) }
            Section("Windows") {
                SettingPicker(store, Settings.interfaceStyle, "Style")
                SettingToggle(store, Settings.tintInterface, "Tint with the theme")
                SettingSlider(store, Settings.windowTransparency, "Window transparency", 0...0.6, step: 0.05) { $0 == 0 ? "Off" : "\(Int(($0 * 100).rounded())) %" }
                SettingToggle(store, Settings.backgroundBlur, "Blur what is behind the window").disabled(store[Settings.windowTransparency] == 0)
                SettingPicker(store, Settings.inactiveWindow, "Inactive windows")
                SettingPicker(store, Settings.toolbar, "Toolbar")
            }
            Section("Conversation") {
                SettingPicker(store, Settings.density, "Density")
                SettingPicker(store, Settings.conversationWidth, "Width")
            }
            Section("Sidebar") {
                SettingSlider(store, Settings.sidebarTextSize, "Text size", 0...20, step: 1) { $0 < Settings.smallestSidebarText ? "System" : "\(Int($0)) pt" }
                SettingToggle(store, Settings.swipeSidebar, "Swipe to show or hide the sidebar")
            }
            Section {
                SettingPicker(store, Settings.animation, "Animation", note: "Reduce Motion in System Settings always turns it off.")
                SettingToggle(store, Settings.controlJK, "⌃J and ⌃K move through search results")
            }
        }
    }
}
