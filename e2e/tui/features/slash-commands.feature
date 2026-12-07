Feature: CLI slash-command UI
  As a user I want the slash-command popup and dispatch to work
  (Enter completes a partial name to the highlighted row; Enter on a full name runs it unless it needs an argument)
  (these scenarios run locally inside `prism` — no LLM call)

  Scenario: Typing a slash shows the command popup
    When I type a forward slash
    Then the popup lists the available commands
    And the first command is highlighted

  Scenario: Enter completes a partial command name and a second Enter runs it
    When I type "/cop" and press Enter
    Then the composer holds "/copy " with the popup closed
    When I press Enter again
    Then I see the "no message to copy" notice

  Scenario: Enter runs a command whose full name I typed
    When I type "/copy" and press Enter once
    Then I see the "no message to copy" notice

  Scenario: Enter completes the full name of a command that needs an argument
    When I type "/heartbeat" and press Enter once
    Then the composer holds "/heartbeat " with the popup closed and no usage notice

  Scenario: The arrow keys move the highlight and Tab completes the command
    When I type "/he" and press the down arrow
    Then the second matching command is highlighted
    When I press the up arrow, Tab and then Enter
    Then I see the "/heartbeat" usage notice

  Scenario: The up arrow recalls the last line I submitted
    Given I ran the "/help" command
    When I press the up arrow in the empty composer
    Then the composer holds "/help" again
