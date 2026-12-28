import Observation

/// Which part of the Settings window is open.
@MainActor
@Observable
final class SettingsModel {
    var pane = SettingsPane.general
    var query = ""
}
