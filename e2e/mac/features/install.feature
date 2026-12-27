Feature: Install the Mac app from the command line
  As a person I want one command that installs or updates the app

  Scenario: Install the app and connect to the agent
    Given the release "v2026.1.1" is out
    When I run the install command
    Then it says "Installed Prism v2026.1.1"
    When I open the installed app
    And I send "How is the build?"
    Then the agent says "The build is green"

  Scenario: Update the app while it is open
    Given the release "v2026.1.1" is out
    And the app is installed and open
    And I write "Half a thought"
    When the release "v2026.1.2" is out
    And I run the install command
    Then it says "Installed Prism v2026.1.2"
    And the app has quit
    When I open the installed app
    Then the composer holds "Half a thought"

  Scenario: An update waits for a form that the person fills in
    Given the release "v2026.1.1" is out
    And the app is installed and open
    And I choose "Tasks" in the menu
    And I press "New Task"
    And I fill "Name" with "Half a task"
    When the release "v2026.1.2" is out
    And I run the install command
    Then it says "Nothing was changed"
    And the form still has the name "Half a task"
    And the installed app has the version "2026.1.1"

  Scenario: A damaged download changes nothing
    Given the release "v2026.1.1" is out
    And the app is installed and open
    When the release "v2026.1.2" is out with a damaged download
    And I run the install command
    Then it says "Nothing was changed"
    And the installed app has the version "2026.1.1"
