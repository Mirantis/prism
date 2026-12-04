Feature: Extensions
  As a user I want to install a WebAssembly extension from the Extensions page,
  run the chat command it adds, let the agent call its tool, switch it off and
  uninstall it. The example extensions' commands answer without a model call.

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

  Scenario: The agent calls an extension's tool
    When I navigate to the extensions page
    And I install the example extension "toolkit"
    Then the extension "Toolkit" is listed as "Loaded"
    When I navigate to the agent chat page
    And I type "Count the words in the text 'the quick brown fox' with the toolkit word_count tool, then reply with exactly the tool's answer." in the chat input
    And I send the message
    Then the agent reply contains "4 words"

  Scenario: An extension's command shows a UI in the conversation
    When I navigate to the extensions page
    And I install the example extension "toolkit"
    Then the extension "Toolkit" is listed as "Loaded"
    When I navigate to the agent chat page
    And I type "/stats one two three" in the chat input
    And I send the message
    Then the UI shows the heading "Text statistics"
