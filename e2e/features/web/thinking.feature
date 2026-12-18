Feature: The model's thinking
  As a user I want to read what the model thought before it replied
  so that I can follow how it reached the answer

  Background:
    Given I am logged in
    And I have a personal agent

  Scenario: A reply shows its thinking folded, opens on a click, and keeps it after a reload
    When I navigate to the agent chat page
    And I type "Without using any tools, count the integers from 1 to 1000 that are divisible by exactly two of 3, 5 and 7. Check the count before you answer, and reply with the count only." in the chat input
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
