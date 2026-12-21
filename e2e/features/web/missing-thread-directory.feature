Feature: A conversation whose directory the agent's machine does not have
  As a user whose conversation started in a directory the agent's machine does
  not have, because the agent runs on another machine or the directory was
  renamed, I want the agent's commands to run in its own workspace instead of
  failing, and the conversation to keep its directory so my client can resume it

  Background:
    Given I am logged in
    And I have a personal agent
    And the newest conversation is rooted at a directory this machine does not have

  Scenario: A command runs in the agent's workspace
    When I navigate to the agent chat page
    And I type "Use shell_exec once with this exact command: echo SHELL-RAN-HERE > missing-directory-shell.txt && echo WROTE-IT. Reply with one line only: RESULT=<the stdout>" in the chat input
    And I send the message
    Then the agent reply contains "RESULT=WROTE-IT"
    And no reply is an error
    And the agent's workspace has a file "missing-directory-shell.txt" holding "SHELL-RAN-HERE"
    And the conversation is still rooted at that directory

  # @slow: two model turns plus a real Claude Code run on Bedrock.
  @slow
  Scenario: A coding task runs in the agent's workspace
    When I navigate to the agent chat page
    And I type "Use the coding_agent tool exactly once, with agent claude-code in edit mode and maxTurns 3, giving it this prompt: Create the file missing-directory-coding.txt in the current directory containing the word DELEGATED-HERE. Use only the Write tool. Then call coding_agent_status with waitMs 30000 until completed is true. Reply with one line only: STOP=<the stopReason>" in the chat input
    And I send the message
    Then the agent reply contains "STOP=end_turn"
    And no reply is an error
    And the agent's workspace has a file "missing-directory-coding.txt" holding "DELEGATED-HERE"
    And the conversation is still rooted at that directory
