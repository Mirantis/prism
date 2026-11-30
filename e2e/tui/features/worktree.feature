Feature: Work in a git worktree
  As a user I want `prism --worktree <name>` to open a git worktree of my
  repository and root the conversation in it, and to remove the worktree on
  exit unless it holds work I want to keep.

  Scenario: An unchanged worktree is removed on exit
    Given a git repository whose .worktreeinclude names its gitignored .env
    When I start prism with --worktree e2e-clean in the repository
    Then the new conversation is rooted in the worktree e2e-clean
    And the worktree e2e-clean is on branch worktree-e2e-clean with a copy of .env
    When I press Ctrl+C
    Then the CLI prints that it removed the worktree and exits with code 0
    And the worktree e2e-clean and its branch are gone

  Scenario: A changed worktree is kept when I answer no
    Given a git repository whose .worktreeinclude names its gitignored .env
    When I start prism with --worktree e2e-kept in the repository
    And I add a new file to the worktree e2e-kept
    And I press Ctrl+C
    Then the CLI names the change and asks whether to remove the worktree
    When I answer no
    Then the CLI prints that it kept the worktree and exits with code 0
    And the worktree e2e-kept still holds the new file

  Scenario: A worktree this session did not create is kept on exit
    Given a git repository whose .worktreeinclude names its gitignored .env
    And the repository already has the worktree e2e-shared
    When I start prism with --worktree e2e-shared in the repository
    And I press Ctrl+C
    Then the CLI prints that it kept the reused worktree and exits with code 0
    And the worktree e2e-shared still exists

  Scenario: A worktree another open session reuses is kept when its creator exits
    Given a git repository whose .worktreeinclude names its gitignored .env
    When I start prism with --worktree e2e-two in the repository
    And I start a second prism with --worktree e2e-two in the repository
    And the second session adds a new file to the worktree e2e-two
    And I press Ctrl+C in the first session
    Then the first CLI prints that another session uses the worktree and exits with code 0
    And the worktree e2e-two still holds the new file

  Scenario: A worktree another session opens while the exit question waits is kept
    Given a git repository whose .worktreeinclude names its gitignored .env
    When I start prism with --worktree e2e-late in the repository
    And I add a new file to the worktree e2e-late
    And I press Ctrl+C
    Then the CLI names the change and asks whether to remove the worktree e2e-late
    When I start a second prism with --worktree e2e-late in the repository
    And I answer yes in the first session
    Then the first CLI prints that another session uses the worktree e2e-late and exits with code 0
    And the worktree e2e-late still holds the new file

  Scenario: A new worktree is removed when --continue finds no conversation
    Given a git repository whose .worktreeinclude names its gitignored .env
    When I start prism with --worktree e2e-continue --continue in the repository
    Then the CLI prints that there is no conversation to continue and exits with code 1
    And the worktree e2e-continue and its branch are gone
