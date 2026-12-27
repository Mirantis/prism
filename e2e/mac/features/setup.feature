Feature: The first open of the Mac app
  As a new person I want the app to install what it needs

  Scenario: Install the agent, after a first try without a network
    Given there is no agent on this Mac and no network
    When I open the app
    And I press "Install Prism"
    Then I see "Download failed"
    When the network is back
    And I press "Try Again"
    Then the app is connected
    When I send "How is the build?"
    Then the agent says "The build is green"

  Scenario: The agent is already here
    Given the agent runs on this Mac
    When I open the app
    Then the app is connected
    And I do not see "Install Prism"
