Feature: Chat in the Mac app
  As a person I want to talk with the agent in a native window

  Scenario: Send a message and read the reply
    When I send "How is the build?"
    Then the agent says "The build is green"
    And the window is called "State of the build"
    And the composer is empty

  Scenario: A message sent while the agent works shows at once and joins the turn
    When I send "take your time"
    And I see "Stop response"
    And I send "also check the tests"
    Then my message "also check the tests" shows
    When the model answers
    Then the agent says "The tests pass too"
    And my message "also check the tests" shows

  Scenario: Stop the agent
    When I send "take your time"
    And I press "Stop response"
    Then I see "Response stopped"

  Scenario: See what the agent did
    When I send "run the tests"
    Then the agent says "All 412 tests passed"
    When I press "1 tool used"
    And I open the tool call
    Then I see "echo 412 tests passed"

  Scenario: Answer a question of the agent
    When I send "ask me something"
    And I press "Production"
    And I press "Send Answer"
    Then my message "Production" shows

  Scenario: Press a button that the agent shows
    When I send "show the deploys"
    Then I see "Deploys per day"
    When I press "Send report"
    Then my message "Send report" shows

  Scenario: Keep what the agent shows
    Given I send "show the deploys"
    And I see "Deploys per day"
    When I copy the table
    Then the clipboard holds the table's rows, with a tab between cells
    When I save the chart as a picture
    Then the picture is a PNG file
    When I press "Open in its own window"
    Then the window is called "Weekly deploys"
    When I press "Skip"
    Then my message "Skip" shows
    And both windows show who pressed it

  Scenario: Find text in a conversation
    Given I send "write a lot"
    And the agent says "Paragraph 60 of a long reply."
    When I type the key "cmd+f"
    And I fill "Find" with "Paragraph 7 "
    Then I see "1/1"

  Scenario: Attach a file
    When I drop the file "notes.txt" on the composer
    And I send "How is the build?"
    Then the agent says "The build is green"
    And the runtime has the file "notes.txt"

  Scenario: A command of the composer
    Given I send "How is the build?"
    And the agent says "The build is green"
    When I write "/con"
    Then I see "/context"
    When I send "/context"
    Then the window shows the context usage

  Scenario: See what changed in the folder
    Given a conversation in a folder with uncommitted changes
    When I send "/diff"
    Then the window shows that "notes.txt" has 1 added and 1 removed line
    And the window shows the new file "todo.txt"

  Scenario: A draft survives a crash
    When I write "Half a thought"
    And the draft is saved
    And the app ends without warning and I open it again
    Then the composer holds "Half a thought"

  Scenario: The runtime restarts during a conversation
    Given I send "How is the build?"
    And the agent says "The build is green"
    When the runtime restarts
    And I send "run the tests"
    Then the agent says "All 412 tests passed"
