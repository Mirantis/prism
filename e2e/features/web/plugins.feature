Feature: Plugins slash command (web)
  As a user I want to see which Agent Plugins are installed and what each one
  contributes, from the web chat. The CLI suite keeps the malformed-plugin
  cases, which need fixtures the web suite does not install, and the agent's
  own call of a plugin's MCP tool.

  Background:
    Given I am logged in
    And I have a personal agent

  Scenario: /plugins lists the installed plugin and what it contributes
    When I navigate to the agent chat page
    And I type "/plugins" in the chat input
    And I send the message
    Then I should see the message "demo v1.2.0" in the conversation

  Scenario: A plugin skill is listed with its plugin
    When I navigate to the agent chat page
    And I type "/skills" in the chat input
    And I send the message
    Then I should see the message "(plugin: demo)" in the conversation

  Scenario: The agent runs a skill contributed by a plugin
    When I navigate to the agent chat page
    And I type "/skills run plugin-marker" in the chat input
    And I send the message
    And I wait for the agent to finish responding
    Then I should see the message "PLUGIN_SKILL_RAN_OK" in the conversation

  Scenario: A plugin's hooks open the conversation and refuse a message
    Given the plugin "guard" with hooks is installed
    When I navigate to the agent chat page
    And I type "/plugins" in the chat input
    And I send the message
    Then I should see the message "Hooks: SessionStart, UserPromptSubmit" in the conversation
    When I type "What is the release codename? Reply with the codename only." in the chat input
    And I send the message
    Then the agent reply contains "ORCHID"
    When I type "Use this key: sk-0123456789abcdefghij" in the chat input
    And I send a message that no turn answers
    Then my message fails with "The plugin guard refused this message: guard keeps API keys out of the conversation."
    And the thread has 1 user message
