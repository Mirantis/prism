Feature: Questions and buttons from the agent in the terminal
  As a user I want to answer the agent's question cards and press the buttons
  of a UI it shows, without leaving the terminal

  Scenario: A question card is answered with the number keys
    When I ask the agent to ask me a question card about "harbor" and "meadow"
    Then the card opens in place of the composer
    When I press Escape
    Then the footer offers to answer the card
    When I press Tab
    Then the card opens again
    When I press 2
    Then my answer "meadow" is stored as my message
    And the conversation shows the answer

  Scenario: A button of a generated UI is pressed with Tab and Enter
    When I ask the agent to show a UI with the buttons "Keep orchid" and "Drop orchid"
    Then the footer offers the buttons
    When I press Tab, Right and Enter
    Then my answer "Drop orchid" is stored as my message
    And the UI shows the pressed button
