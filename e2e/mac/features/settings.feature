Feature: Settings that the app shares with the terminal UI
  As a person I want one settings file for both clients

  Scenario: A choice in the app keeps the rest of the file
    Given the settings file holds a setting of the terminal UI
    When I choose "Settings…" in the menu
    And I open the settings pane "Interface"
    And I choose the appearance "Light"
    Then the file has the appearance "light"
    And the file still has the setting of the terminal UI

  Scenario: An edit of the file applies at once
    When I edit the file to use another address
    Then the app is connected to that address

  Scenario: A theme is the app's own choice
    Given the settings file has the dark theme "solarized-dark" for both clients
    When I choose "Settings…" in the menu
    And I open the settings pane "Interface"
    Then the theme "Solarized Dark" is chosen
    When I press "Tokyo Night"
    Then the app's dark theme is "tokyo-night"
    And the terminal UI's dark theme is still "solarized-dark"

  Scenario: Search finds a setting
    When I choose "Settings…" in the menu
    And I fill "Search settings" with "ligatures"
    And I press "Text"
    Then I see "Ligatures"

  Scenario: See when a heartbeat ends
    When I choose "Settings…" in the menu
    And I open the settings pane "Profile"
    And I press "Run Now"
    Then the last heartbeat is "running"
    And I can use "Heartbeat"
    When the model answers
    Then the last heartbeat is "done"

  Scenario: See a heartbeat that started by itself
    Given a heartbeat runs
    When I choose "Settings…" in the menu
    And I open the settings pane "Profile"
    Then the last heartbeat is "running"
    When the model answers
    Then the last heartbeat is "done"

  Scenario: A new shortcut works
    Given the settings file gives "show-tasks" the shortcut "cmd+shift+y"
    When I type the key "cmd+shift+y"
    Then the window is called "Tasks"
