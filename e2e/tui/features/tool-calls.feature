Feature: CLI tool-call expansion
  As a user I want to see each tool call the agent made, and its full
  command and output with Ctrl+O, without the keypress leaking into the input

  Scenario: Ctrl+O shows the latest tool calls in full and again hides them
    When I ask the agent to run a shell command echoing "prism-toolcall"
    Then the tool call shows as a row with its command
    When I press Ctrl+O
    Then the command and its output are shown
    And the footer offers to collapse them
    When I press Ctrl+O again
    Then the footer offers the tool details again
    And the composer is still empty
