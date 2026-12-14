Feature: OpenCode provider
  As an operator I want to run Prism with LLM_PROVIDER=opencode
  so the agent works on an OpenCode Go subscription the way OpenCode Go asks a client to

  Scenario: Boots with opencode and names the models OpenCode serves
    Then the startup log reports provider "opencode" routing "direct"
    And the llm-provider endpoint reports "opencode" with no missing settings
    And the startup log names the served models for the unserved classification model

  Scenario: Each conversation sends its own stable OpenCode session as Prism Agent
    Given I sent "FIRST_ONE" and "FIRST_TWO" in one conversation
    When I start a new conversation and send "SECOND_ONE"
    Then both chat requests of the first conversation sent one session
    And the chat request of the second conversation sent another session
    And every request to OpenCode named Prism Agent as its user agent
    And every model request sent the OpenCode key
