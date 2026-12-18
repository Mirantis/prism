Feature: Extensions
  As a user I want to install a WebAssembly extension from the Extensions page,
  run the chat command it adds, let the agent call its tool, open the page it
  draws, switch it off and uninstall it. The example extensions' commands answer
  without a model call.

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

  Scenario: An extension's page follows the agent's tool calls while it is open
    When I navigate to the extensions page
    And I install the example extension "tool_activity"
    Then the extension "Tool activity" is listed as "Loaded"
    When I open the extension page "Tool activity" from the sidebar in a second tab
    Then the extension page says "No tool calls yet. This page updates as the agent works."
    When I navigate to the agent chat page
    And I type "Search my past conversations for the word kumquat with the search_conversations tool, then reply with exactly the word FINISHED." in the chat input
    And I send the message
    Then the extension page shows a table with the cell "search_conversations"
    And the agent reply contains "FINISHED"
    And the chat composer should be ready for input again
    When I press "Reset" on the extension page
    Then the extension page says "No tool calls yet. This page updates as the agent works."

  Scenario: A visible extension page refreshes automatically
    When I navigate to the extensions page
    And I install the example extension "live_clock"
    Then the extension "Live clock" is listed as "Loaded"
    When I open the extension page "Live clock" from the sidebar in a second tab
    Then the clock on the extension page advances automatically

  Scenario: A background worker updates a page with polling off
    When I navigate to the extensions page
    And I install the example extension "worker_counter"
    Then the extension "Worker counter" is listed as "Loaded"
    When I open the extension page "Worker counter" from the sidebar in a second tab
    Then the worker counter advances on the extension page

  Scenario: An extension's hooks open the conversation, refuse a message and continue a turn
    When I navigate to the extensions page
    And I install the example extension "house_rules"
    Then the extension "House rules" is listed as "Loaded"
    When I navigate to the agent chat page
    And I type "On which weekday does this team deploy to production? Reply with the weekday only." in the chat input
    And I send the message
    Then the agent reply contains "Tuesday"
    When I type "Use this key: sk-0123456789abcdefghij" in the chat input
    And I send a message that no turn answers
    Then my message fails with "house-rules keeps API keys out of the conversation."
    And the thread has 1 user message
    When I type "Name one step of a production deploy, in a few words. #review" in the chat input
    And I send the message
    Then the agent answers the extension's request to go on
