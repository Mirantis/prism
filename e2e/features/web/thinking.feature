Feature: The model's thinking
  As a user I want to read what the model thought before it replied
  so that I can follow how it reached the answer

  Background:
    Given I am logged in
    And I have a personal agent

  Scenario: A reply shows its thinking folded, opens on a click, and keeps it after a reload
    When I navigate to the agent chat page
    And I type "Before answering, reason carefully: what is the smallest positive integer that leaves remainder 1 when divided by 2, 3, 4, 5 and 6, and is divisible by 7? Reply with the number only." in the chat input
    And I send the message
    Then I should see an agent response in the conversation
    And the reply shows a closed Thinking section above its text
    When I open the Thinking section
    Then the thinking text is shown
    When I close the Thinking section
    Then the thinking text is hidden
    When I reload the chat page
    Then the reply shows a closed Thinking section above its text
    When I open the Thinking section
    Then the thinking text is shown
