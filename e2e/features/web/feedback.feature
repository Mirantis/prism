Feature: The agent sends feedback to the Prism team
  As a person talking to an agent
  I want it to send my feedback for me
  so that the Prism team learns what is missing or does not work

  Background:
    Given I am logged in
    And I have a personal agent

  Scenario: The agent shows the feedback, and sends it once I agree
    When I navigate to the agent chat page
    And I type "Send feedback to the Prism team: the CSV export drops the header row (FB-7Q2). Write the text you will send in your reply first, and do not use a question card." in the chat input
    And I send the message
    Then the agent has finished its turn
    When I type "Yes, send it as written." in the chat input
    And I send the message
    Then a "problem" feedback telemetry event holds "FB-7Q2"
