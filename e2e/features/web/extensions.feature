Feature: Extensions
  As a user I want to install a WebAssembly extension from the Extensions page,
  run the chat command it adds, switch it off and uninstall it. The example
  extension's /hello command answers without a model call.

  Background:
    Given I am logged in
    And I have a personal agent

  Scenario: Install an extension and run its command in the chat
    When I navigate to the extensions page
    And I install the example extension "hello_command"
    Then the extension "Hello command" is listed as "Loaded"
    When I navigate to the agent chat page
    And I type "/" in the chat input
    Then the command popup should list "/hello"
    When I type "/hello Ada" in the chat input
    And I send the message
    Then I should see the message "Hello, Ada!" in the conversation

  Scenario: A disabled extension's command leaves the chat, and uninstalling it empties the page
    When I navigate to the extensions page
    And I install the example extension "hello_command"
    And I disable the extension "Hello command"
    And I navigate to the agent chat page
    And I type "/" in the chat input
    Then the command popup should not list "/hello"
    When I navigate to the extensions page
    And I uninstall the extension "Hello command"
    Then the extensions page says no extension is installed
