Feature: Replayed thinking after a change to earlier history
  As a user I want the agent to keep answering in a conversation whose earlier
  messages the runtime changed, so a long conversation never stops working

  Background:
    Given I am logged in
    And I have a personal agent

  Scenario: The agent answers after an earlier message changed
    When I navigate to the agent chat page
    And I type "Without using any tools, work out the last three digits of 7 to the power 222. Check the result before you answer, and reply with the three digits only." in the chat input
    And I send the message
    Then the agent's reply holds a signed thinking block
    When the first message of the conversation changes in the stored history
    And I type "Reply with the word REPLAY-OK and nothing else." in the chat input
    And I send the message
    Then the agent reply contains "REPLAY-OK"
    And no reply is an error
    And the runtime records that thinking was dropped for a changed conversation

  Scenario: Unchanged history keeps its thinking
    When I navigate to the agent chat page
    And I type "Without using any tools, work out the last three digits of 7 to the power 222. Check the result before you answer, and reply with the three digits only." in the chat input
    And I send the message
    Then the agent's reply holds a signed thinking block
    When I type "Reply with the word REPLAY-OK and nothing else." in the chat input
    And I send the message
    Then the agent reply contains "REPLAY-OK"
    And no reply is an error
    And the runtime records no dropped thinking
