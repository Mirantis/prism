Feature: CLI commands for the conversation, its context, its changes and feedback
  As a user I want to start over, see what fills the context, see the changes in my
  folder and write to the Prism team without leaving the CLI
  (these scenarios make no LLM call)

  Scenario: /clear starts a new conversation with empty context
    Given I launched the CLI and ran "/help"
    When I run "/clear"
    Then the help text is gone from the screen
    And the agent has two conversations

  Scenario: /context draws a grid of cells in a terminal without pictures
    Given I launched the CLI
    When I run "/context"
    Then the CLI shows the context breakdown as a grid
    And the breakdown lists "Messages" and "Free space"

  Scenario: /context draws a pie chart in a kitty terminal
    Given I launched the CLI in a kitty terminal
    When I run "/context"
    Then the CLI stores a picture in the terminal
    And the breakdown lists "Messages" and "Free space"

  Scenario: /diff shows the uncommitted changes beside the chat
    Given I launched the CLI in a git repository with a changed file
    When I run "/diff"
    Then the panel shows the changed file and its added line
    When I run "/diff" again
    Then the panel is gone

  Scenario: /feedback sends what I write to the Prism team
    Given I launched the CLI
    When I run "/feedback"
    And I choose "Bug report" and send "the export drops the header row (TUI-FB-3K9)"
    Then the CLI says the feedback was sent
    And a "problem" feedback event from the form holds "TUI-FB-3K9"
