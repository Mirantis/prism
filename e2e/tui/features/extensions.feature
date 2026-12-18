Feature: Extensions
  `prism extension` installs and removes an extension from the command line, and
  the TUI lists it in `/extensions` and runs its slash command. The example
  `hello-command` extension answers `/hello <name>` with a greeting and makes no
  model call. The example `house-rules` extension declares hooks, and its
  `prompt-submit` hook refuses a message that holds an API key before any model
  call.

  Scenario: an extension installed from the command line runs its command in the TUI
    When I run "prism extension install" with the hello-command example
    Then the command prints "Installed hello-command 0.1.0 (loaded)" and exits 0
    When I open the extensions panel
    Then I see "hello-command"
    And I see "/hello"
    When I close the panel
    And I run "/hello Ada"
    Then I see "Hello, Ada!"
    When I type "/hello" and press Enter once
    Then I see "Hello, world!"
    When I run "prism extension uninstall hello-command"
    Then the command prints "Uninstalled hello-command" and exits 0
    When I run "prism extension list"
    Then the command prints "No extensions installed." and exits 0

  Scenario: the TUI lists an extension's hooks and shows why it refused a message
    When I run "prism extension install" with the house-rules example
    Then the command prints "Installed house-rules 0.1.0 (loaded)" and exits 0
    When I open the extensions panel
    Then I see "hooks: conversation-start, prompt-submit"
    When I close the panel
    And I run "Use this key: sk-0123456789abcdefghij"
    Then I see "✗ not sent: The extension house-rules refused"
    When I run "prism extension uninstall house-rules"
    Then the command prints "Uninstalled house-rules" and exits 0
