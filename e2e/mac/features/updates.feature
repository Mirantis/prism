Feature: Updates of the Mac app
  As a person I want updates without work, and only the real ones

  Scenario: An update downloads by itself and installs when I quit
    Given a newer version is released
    Then I see "Version 2026.1.2 is ready"
    When I write "Kept through the update"
    And I quit the app
    Then the app on disk becomes version "2026.1.2"
    When I open the app again
    Then the composer holds "Kept through the update"

  Scenario: An update that somebody changed is refused, and the real one installs after it
    Given a newer version is released, and somebody changed the download
    And updates do not download by themselves
    When I open the app
    And I check for updates
    And I press "Update"
    Then I see "The update failed"
    And the app on disk is still version "2026.1.1"
    When the real download is back
    And I press "Try Again"
    Then I see "Version 2026.1.2 is ready"

  Scenario: There is nothing newer
    Given no newer version is released
    When I check for updates
    Then I see "This is the newest version."
