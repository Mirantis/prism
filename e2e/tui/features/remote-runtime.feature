Feature: An agent on another machine
  As a user of an agent that runs on another machine, I want prism to start my
  conversations in the agent's own workspace, because that machine cannot see
  the folder I start prism in.

  Scenario: A new conversation records no folder, and the header shows none
    When I start prism in a project folder against an agent on another machine
    Then the new conversation has no folder
    And the header does not show the project folder

  Scenario: --continue opens the agent's most recently updated conversation
    Given the agent has a conversation started in another folder
    When I start prism with --continue in a project folder against an agent on another machine
    Then that conversation becomes the active conversation

  Scenario: --worktree is refused
    When I start prism with --worktree in a project folder against an agent on another machine
    Then the CLI prints that an agent on another machine cannot use --worktree and exits with code 1
