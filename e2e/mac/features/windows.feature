Feature: Windows, Quick Ask and the menus
  As a person I want the app to work as a Mac app does

  Scenario: Quick Ask keeps its reply in the panel and opens it in a window
    When I choose "Quick Ask" in the menu
    And I send "How is the build?"
    Then the agent says "The build is green"
    When I press "Open in a window"
    Then the window is called "State of the build"
    And there are 2 windows

  Scenario: A link opens a conversation
    Given I send "How is the build?"
    And the agent says "The build is green"
    When I choose "New Conversation" in the menu
    And I open the link to that conversation
    Then the agent says "The build is green"

  Scenario: A link with a text sends nothing
    When I open the link "prism://new?text=Look%20at%20this"
    Then the composer holds "Look at this"

  Scenario: Windows and drafts come back after a restart
    Given I send "How is the build?"
    And the agent says "The build is green"
    And I write "Kept for later"
    And I choose "New Window" in the menu
    And I choose "Tasks" in the menu
    When I quit the app and open it again
    Then there are 2 windows
    And the window is called "State of the build"
    And the window is called "Tasks"
    And the composer holds "Kept for later"

  Scenario: The app quits while the search is open
    Given I send "How is the build?"
    And the agent says "The build is green"
    And I open the search
    When I quit the app and open it again
    Then the window is called "State of the build"

  Scenario: A new conversation is in the sidebar at once, and only once
    Given I send "How is the build?"
    And the agent says "The build is green"
    When I choose "New Conversation" in the menu
    Then the sidebar has a new empty conversation, and it is selected
    When I ask for one more new conversation
    Then the sidebar has the same conversations
    When I send "run the tests"
    Then the agent says "All 412 tests passed"

  Scenario: What I type right after New Conversation stays
    Given I send "How is the build?"
    And the agent says "The build is green"
    When I ask for a new conversation and type "Hello" at once
    Then the new conversation has "Hello" in its composer

  Scenario: A new conversation at launch stays open
    Given I send "How is the build?"
    And the agent says "The build is green"
    When the app ends without warning and I open it again at once in a new conversation
    Then the new conversation stays open

  Scenario: A new window shows the latest conversation
    Given I send "How is the build?"
    And the agent says "The build is green"
    When I choose "New Window" in the menu
    Then both windows show "The build is green"

  Scenario: Search finds a command
    When I type the key "cmd+k"
    And I fill "Search" with "activity"
    And I press "Activity"
    Then the window is called "Activity"

  Scenario: The agent's reply counts as news
    When I send "How is the build?"
    Then the agent says "The build is green"
    And the app reports a "reply"

  Scenario: The Ask Prism action gives the reply
    When another app asks Prism "How is the build?"
    Then it gets "The build is green"

  Scenario: The app stays in the background
    When I send "How is the build?"
    And I choose "New Window" in the menu
    Then the agent says "The build is green"
    And Prism is not the app in front
