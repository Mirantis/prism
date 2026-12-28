Feature: Voice chat, dictation and the agent's computer
  As a person I want to talk with the agent and see its screen

  Scenario: Talk with the agent
    When I press "Voice chat"
    Then the caption shows "How long is the codename?"
    And the caption shows "Twelve characters, all capitals."
    And the agent says "Twelve characters, all capitals."
    When I choose "New Conversation" in the menu
    And I press "Show Conversation"
    And I press "End voice chat"
    Then the call is over
    And I see "Twelve characters, all capitals."

  Scenario: Dictate a message
    When I press "Dictate"
    And I speak for a second
    And I press "Done"
    Then the composer has the dictated words

  Scenario: Take control of a computer
    Given the computer "Studio" is linked
    When I choose "Computer" in the menu
    And I press "Take Control"
    And I see "Return Control"
    And I type the key "a"
    Then the computer gets the key "a"
    When I press "Return Control"
    Then I see "Take Control"

  Scenario: See the computer that the agent uses
    Given the computer "Studio" is linked
    When I send "use the computer Studio and wait"
    Then the conversation shows that the agent uses "Studio"
    When I press that computer
    Then I see "The agent is working"
    When I press "Stop Task"
    Then the agent is idle

  Scenario: Take control beside a conversation
    Given the computer "Studio" is linked
    When I send "use the computer Studio and wait"
    And the conversation shows that the agent uses "Studio"
    And I press that computer
    And I press "Take Control"
    Then the window is called "Computer"
    And I see "Return Control"
    When I type the key "a"
    Then the computer gets the key "a"
    When I press "Return Control"
    Then the computer is beside the conversation

  Scenario: Do a step for the agent on its computer
    Given the computer "Studio" is linked
    When I send "use the computer Studio"
    And I see "Prism needs your help on its computer"
    And I press "Open Computer"
    And I press "Take Control"
    Then the window is called "Computer"
    And the agent is stopped until I return control
    When I press "Return Control"
    Then I see "Computer help completed"
