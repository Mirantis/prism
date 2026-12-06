Feature: What fills the context
  As a user I want to see which parts of a conversation fill the model's context
  window, so I know what to trim before it runs out

  Background:
    Given I am logged in
    And I have a personal agent

  Scenario: /context shows the breakdown after a turn
    When a chat turn completes
    And I type "/context" in the chat input
    And I send the message
    Then the context breakdown names the thread's model
    And the context breakdown lists "Messages"
    And the context breakdown lists "Free space"
