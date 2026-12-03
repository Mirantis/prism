Feature: CLI colour themes
  As a user I want to choose how the TUI looks, preview a theme before I keep it,
  follow my terminal between light and dark, and make my own themes

  Scenario: Moving through the picker previews a theme and Esc keeps the old one
    When I open the theme picker
    Then I see the themes beside a sample diff
    When I move to "Dracula"
    Then the terminal background becomes "#282a36"
    When I press Esc
    Then the terminal gets its own colours back
    And no setting was written

  Scenario: Enter keeps the chosen theme for the next session
    When I open the theme picker
    And I move to "Dracula" and press Enter
    Then settings.json holds the theme "dracula"
    When I start Prism again
    Then the terminal background becomes "#282a36"

  Scenario: Auto follows the terminal when it turns light
    Given Auto pairs "solarized-light" with "tokyo-night"
    When I start Prism again
    Then the terminal background becomes "#1a1b26"
    When the terminal reports that it turned light
    Then the terminal background becomes "#fdf6e3"

  Scenario: A theme made in the editor is saved and chosen
    When I open the theme picker
    And I choose "New custom theme…"
    And I name the theme "Dusk" and set its accent to "#bd93f9"
    And I press Enter
    Then the theme file "dusk.json" holds the name "Dusk" and the accent "#bd93f9"
    And settings.json holds the theme "custom:dusk"

  Scenario: A theme file written while the TUI runs shows at once, and a broken one is named
    When I write the theme file "sunset.json" and a broken "broken.json"
    Then I see "~/.prism/themes/broken.json is not a theme Prism can load"
    When I open the theme picker
    Then I see "Sunset · custom"
